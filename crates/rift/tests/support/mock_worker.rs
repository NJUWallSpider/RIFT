use rift_core::{
    bounds::Finite,
    protocol::{PROTOCOL_VERSION, WorkerMessage, WorkerStatus},
};
use std::{
    io::{self, Write},
    process::Command,
    time::Duration,
};

const VERSION: &str = "rift-test-worker";

fn main() -> anyhow::Result<()> {
    if std::env::args_os().any(|arg| arg == "--probe") {
        println!(
            "{}",
            serde_json::json!({
                "protocol_version": PROTOCOL_VERSION,
                "backend": "highs",
                "version": VERSION,
            })
        );
        return Ok(());
    }
    let mut stdout = io::stdout().lock();
    send(
        &mut stdout,
        WorkerMessage::Version {
            protocol_version: PROTOCOL_VERSION,
            version: VERSION.into(),
        },
    )?;
    send(
        &mut stdout,
        WorkerMessage::Log {
            text: "test solver started\n".into(),
        },
    )?;
    let scenario = std::env::var("RIFT_TEST_SCENARIO").unwrap_or_default();
    let (status, bound) = match scenario.as_str() {
        "first" => {
            submit(&mut stdout, "=obj= 4\nX 2\nY 1\n")?;
            (WorkerStatus::Optimal, Some(4.0))
        }
        "export_gate" => {
            std::fs::write("ready", "")?;
            while !std::path::Path::new("continue").is_file() {
                std::thread::sleep(Duration::from_millis(10));
            }
            incumbent(&mut stdout, 4.0)?;
            (WorkerStatus::Optimal, Some(4.0))
        }
        "inject" => {
            incumbent(&mut stdout, 8.0)?;
            let mut args = std::env::args_os();
            if args.any(|a| a == "--solution-dir") {
                let dir = std::path::PathBuf::from(args.next().unwrap());
                for expected in [6, 4] {
                    let mut line = String::new();
                    io::stdin().read_line(&mut line)?;
                    let id = line.trim().parse::<rift_core::ArtifactId>()?;
                    let bytes = std::fs::read(dir.join(format!("{id}.sol")))?;
                    // The original submissions have a slightly inaccurate header.
                    assert_eq!(
                        bytes,
                        format!("=obj= {expected}e0\nx {expected}\n").as_bytes()
                    );
                    assert_eq!(id, rift_core::ArtifactId::of(&bytes));
                    if expected == 6 {
                        send(
                            &mut stdout,
                            WorkerMessage::DualBound {
                                value: 2.0.try_into()?,
                            },
                        )?;
                    }
                }
                std::fs::write("injected", "6 4")?;
            } else {
                assert_eq!(io::stdin().read_line(&mut String::new())?, 0);
            }
            (WorkerStatus::Limit, Some(4.0))
        }
        "infeasible" => (WorkerStatus::Infeasible, None),
        "uncertain" => (WorkerStatus::InfeasibleOrUnbounded, None),
        "crash" => std::process::exit(23),
        "sleep" => {
            let mut child = Command::new("/bin/sleep").arg("100").spawn()?;
            std::fs::write("descendant.pid", child.id().to_string())?;
            child.wait()?;
            (WorkerStatus::Interrupted, None)
        }
        "split_threads" | "limit" => {
            if scenario == "split_threads" {
                let mut args = std::env::args().skip_while(|arg| arg != "--threads");
                assert_eq!(args.nth(1).as_deref(), Some("2"));
                for name in [
                    "OMP_NUM_THREADS",
                    "OPENBLAS_NUM_THREADS",
                    "MKL_NUM_THREADS",
                    "NUMEXPR_NUM_THREADS",
                ] {
                    assert_eq!(std::env::var(name)?.as_str(), "2", "{name}");
                }
                std::fs::write("threads-checked", "2")?;
            }
            std::thread::sleep(Duration::from_secs(100));
            (WorkerStatus::Limit, None)
        }
        "bound_hold" => {
            send(
                &mut stdout,
                WorkerMessage::DualBound {
                    value: 4.0.try_into()?,
                },
            )?;
            std::thread::sleep(Duration::from_secs(100));
            (WorkerStatus::Limit, None)
        }
        "incumbent_hold" => {
            incumbent(&mut stdout, 4.0)?;
            std::thread::sleep(Duration::from_secs(100));
            (WorkerStatus::Limit, None)
        }
        "many_bounds" => {
            for value in -800..0 {
                send(
                    &mut stdout,
                    WorkerMessage::DualBound {
                        value: f64::from(value).try_into()?,
                    },
                )?;
            }
            (WorkerStatus::Limit, None)
        }
        "cross" => {
            incumbent(&mut stdout, 4.0)?;
            (WorkerStatus::Optimal, Some(5.0))
        }
        "wide" => {
            incumbent(&mut stdout, 4.0)?;
            (WorkerStatus::Optimal, Some(2.0))
        }
        _ => {
            incumbent(&mut stdout, 4.0)?;
            (WorkerStatus::Optimal, Some(4.0))
        }
    };
    send(
        &mut stdout,
        WorkerMessage::Finished {
            status,
            native_status: format!("mock_{status:?}"),
            bound: bound.map(Finite::try_from).transpose()?,
        },
    )?;
    Ok(())
}

fn send(output: &mut impl Write, message: WorkerMessage) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(&message)?;
    output.write_all(&(bytes.len() as u32).to_be_bytes())?;
    output.write_all(&bytes)?;
    output.flush()?;
    Ok(())
}

fn incumbent(output: &mut impl Write, value: f64) -> anyhow::Result<()> {
    submit(output, &format!("=obj= {value:e}\nx {value:e}\n"))
}

fn submit(output: &mut impl Write, solution: &str) -> anyhow::Result<()> {
    send(
        output,
        WorkerMessage::Incumbent {
            solution_bytes: solution.len() as u64,
        },
    )?;
    output.write_all(solution.as_bytes())?;
    output.flush()?;
    Ok(())
}
