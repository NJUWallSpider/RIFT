"""Render the published step curves from aggregate counts, using only Python 3."""
import csv
import math
from pathlib import Path

ASSETS = Path(__file__).resolve().parent / "assets"
with (ASSETS / "benchmark-cumulative.csv").open(encoding="utf-8") as source:
    rows = list(csv.DictReader(source))
times = [float(row["seconds"]) for row in rows]
assert times[0] == .1 and times[-1] == 3600 and times == sorted(set(times))


def x(t):
    return 76 + 794 * math.log(t / .1) / math.log(36000)


def y(n):
    return 432 - 1.45 * n


svg = ['''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1224 520" role="img" aria-labelledby="title desc">
<title id="title">MIPLIB 2017 Benchmark v2 · 240 instances</title>
<desc id="desc">Number solved by time on a logarithmic scale. Gurobi-8 leads at one minute. RIFT finishes with 236 solved and Gurobi-8 with 231. The simulated portfolio solves 172, HiGHS-8 solves 169 and HiGHS-4 solves 162.</desc>
<style>
text {font: 16px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; fill:#50637a; font-variant-numeric:tabular-nums}
.head {font-size:19px;font-weight:650;fill:#13273a}
.label {font-weight:600;fill:#13273a}
.total {font-size:20px;font-weight:700;fill:#13273a}
</style>
<rect width="1224" height="520" rx="14" fill="#f7f9fc"/>
<text x="28" y="40" class="head">Instances solved</text>
<text x="1190" y="40" text-anchor="end">240 instances  ·  0.01% target gap  ·  1 hour per instance</text>''']
for n in range(0, 241, 40):
    svg.append(f'<path d="M76 {y(n)}H870" stroke="#d5e0e8"/>')
    svg.append(f'<text x="62" y="{y(n)+6}" text-anchor="end">{n}</text>')
for t, label in [(.1, "0.1 s"), (1, "1 s"), (10, "10 s"), (60, "1 min"),
                 (600, "10 min"), (3600, "1 h")]:
    pos = round(x(t), 2)
    svg.append(f'<path d="M{pos} 84V432" stroke="#c6d4df" stroke-dasharray="4 5"/>')
    svg.append(f'<text x="{pos}" y="462" text-anchor="middle">{label}</text>')
svg.append('<text x="473" y="498" text-anchor="middle">Elapsed time · log scale</text>')
for key, name, color, width, tag in [
    ("highs4", "HiGHS-4", "#8a68aa", 2, 269),
    ("highs8", "HiGHS-8", "#63778a", 2.1, 231),
    ("highs4_cp_sat4", "HiGHS-4 ∥ CP-SAT-4", "#008778", 2.6, 193),
    ("gurobi8", "Gurobi-8", "#285bb9", 3.2, 120),
    ("rift", "RIFT", "#d85d0d", 3.6, 82),
]:
    values = [int(r[key]) for r in rows]
    assert values == sorted(values) and 0 <= values[0] <= values[-1] <= 240
    path = f"M76 {y(values[0])}"
    for i in range(1, len(values)):
        if values[i] != values[i-1]:
            path += f"H{x(times[i]):.2f}V{y(values[i]):.2f}"
    end = y(values[-1])
    svg.append(f'<path d="{path}H870" fill="none" stroke="{color}" stroke-linejoin="round" stroke-width="{width}"/>')
    svg.append(f'<path d="M870 {end:.2f}H880L910 {tag}H926" fill="none" stroke="{color}" stroke-width="1.5"/>')
    svg.append(f'<circle cx="870" cy="{end:.2f}" r="4" fill="{color}" stroke="white"/>')
    svg.append(f'<text class="label" x="936" y="{tag+6}">{name}</text>')
    svg.append(f'<text class="total" x="1190" y="{tag+6}" text-anchor="end">{values[-1]}</text>')
svg.append("</svg>")
(ASSETS / "benchmark-cumulative.svg").write_text("\n".join(svg) + "\n", encoding="utf-8")
