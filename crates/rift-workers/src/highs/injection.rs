//! Private Controller -> HiGHS input. Read immutable, checked SOL artifacts
//! off the solver thread. Only the latest improvement needs a callback.
use anyhow::{Context, Result, ensure};
use rift_core::ArtifactId;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufRead, BufReader},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};

pub(super) struct Solution {
    pub id: ArtifactId,
    pub objective: f64,
    pub values: Vec<f64>,
}

#[derive(Default)]
pub(super) struct Inbox(Mutex<Option<Solution>>);

impl Inbox {
    pub fn take(&self) -> Option<Solution> {
        self.0.try_lock().ok()?.take()
    }
}

pub(super) fn listen(dir: PathBuf, names: Arc<[Box<str>]>) -> io::Result<Arc<Inbox>> {
    let inbox = Arc::new(Inbox::default());
    let pending = Arc::clone(&inbox);
    // One solve per worker process. Closing controller stdin ends the reader.
    thread::Builder::new()
        .name("rift-solutions".into())
        .spawn(move || {
            let mut indices = None;
            for line in io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                let Ok(id) = line.parse::<ArtifactId>() else {
                    continue;
                };
                let index = indices.get_or_insert_with(|| {
                    names
                        .iter()
                        .enumerate()
                        .map(|(i, name)| (name.as_ref(), i))
                        .collect()
                });
                let result = File::open(dir.join(format!("{id}.sol")))
                    .map_err(anyhow::Error::from)
                    .and_then(|file| decode(id, BufReader::new(file), index));
                match result {
                    Ok(solution) => {
                        let old = pending.0.lock().expect("solution inbox").replace(solution);
                        drop(old);
                    }
                    Err(error) => eprintln!("HiGHS skipped solution {id}: {error:#}"),
                }
            }
        })?;
    Ok(inbox)
}

fn number(text: &str) -> Result<f64> {
    // MIPLIB also accepts Fortran-style exponents.
    let value: f64 = if text.contains(['d', 'D']) {
        text.replace(['d', 'D'], "e").parse()?
    } else {
        text.parse()?
    };
    ensure!(value.is_finite(), "non-finite solution value");
    Ok(value)
}

fn decode(
    id: ArtifactId,
    mut sol: impl BufRead,
    indices: &HashMap<&str, usize>,
) -> Result<Solution> {
    // The checker writes the recomputed objective on line one. Its sparse
    // body uses SOL aliases and leaves zero-valued columns implicit.
    let mut line = String::new();
    sol.read_line(&mut line)?;
    let objective = number(
        line.trim()
            .strip_prefix("=obj= ")
            .context("missing SOL objective")?,
    )?;
    let mut values = vec![0.0; indices.len()];
    loop {
        line.clear();
        if sol.read_line(&mut line)? == 0 {
            break;
        }
        let mut fields = line
            .split(|c: char| c.is_ascii_whitespace() || c == '\x0b')
            .filter(|s| !s.is_empty());
        let Some(name) = fields.next() else { continue };
        let index = *indices.get(name).context("unknown SOL variable")?;
        values[index] = number(fields.next().context("missing SOL value")?)?;
        ensure!(fields.next().is_none(), "extra SOL fields");
    }
    Ok(Solution {
        id,
        objective,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_sol_uses_original_order_aliases_and_implicit_zeros() -> Result<()> {
        let index = HashMap::from([("X_Y", 0), ("zero", 1), ("a", 2)]);
        let sol = b"=obj= -2e1\n\na +.25d+1\r\nX_Y -2D0\n";
        let s = decode(ArtifactId::of(sol), &sol[..], &index)?;
        assert_eq!(s.objective, -20.0);
        assert_eq!(s.values, [-2.0, 0.0, 2.5]);
        for bad in ["q 1", "a NaN", "a 1e500", "a"] {
            let text = format!("=obj= 1\n{bad}\n");
            assert!(decode(s.id, text.as_bytes(), &index).is_err());
        }
        Ok(())
    }
}
