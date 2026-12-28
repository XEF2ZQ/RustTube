"""Generate the SVG charts used by README.md (RustTube Z5).

Input:  docs/z5/measurements.json   discharge readings and the power model's numbers
Output: docs/z5/charts/*.svg         standard library only:  python tools/make_z5_charts.py

The chart style is the house style of Thorium Z5 (github.com/XEF2ZQ/thorium-z5,
tools/make_charts.py, same author): horizontal bars from zero, the reference build
as a dashed line, the candidate on top with its marker, legend and footer below.
"""
import json
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs" / "z5" / "charts"
DATA = json.loads((ROOT / "docs/z5/measurements.json").read_text(encoding="utf-8"))
B = {b["id"]: b for b in DATA["builds"]}
MODEL = DATA["model"]
CAP = DATA["battery_full_charge_wh"]

FONT = "Segoe UI, Helvetica Neue, Arial, sans-serif"
INK, MUTED, GRID = "#262626", "#6b6b6b", "#dcdcdc"
GOOD, BAD = "#1e7b34", "#b3261e"

# id -> (legend name, colour). Order = bar order inside a group (candidate on top).
BUILDS = [
    ("layer", "RustTube Z5 · DirectComposition video layer (this fork)", "#C0504D"),
    ("original", "RustTube 1.4.0 · original software rendering, same toolchain", "#4F81BD"),
    ("texture", "First GPU fork · shared texture redrawn by GPUI every frame", "#1a1a1a"),
]
PRED_VS_MEAS = [
    ("model", "Power model, written before the readings (60 fps)", "#8064A2"),
    ("measured", "Measured: one battery-discharge reading per build", "#C0504D"),
]


ON_DEMAND = [
    ("after", "RustTube Z5 now · frames on demand", "#C0504D"),
    ("before", "RustTube Z5 before · every window woken on every screen refresh", "#8a8a8a"),
]


def text(x, y, s, size=12, color=INK, anchor="start", weight="normal", extra=""):
    return (f'<text x="{x:.1f}" y="{y:.1f}" font-family="{FONT}" font-size="{size}" fill="{color}" '
            f'text-anchor="{anchor}" font-weight="{weight}" {extra}>{escape(str(s))}</text>')


def ticks_for(xmax, step):
    return [round(i * step, 2) for i in range(int(round(xmax / step)) + 1)]


def hbar_chart(name, title, subtitle, groups, xmax, ticks, fmt, footer, ref=None, series=BUILDS,
               label_w=200, unit_note=None):
    """groups: [(label, sublabel, [values per series], marker_or_None)]  (Thorium Z5 house style)"""
    W, bar_h, gap, ggap = 960, 15, 2, 16
    x0, x1 = label_w + 20, W - 150
    top = 92 if subtitle else 70
    gh = len(series) * (bar_h + gap) - gap
    H = top + len(groups) * (gh + ggap) + 40 + 22 * len(series) + 40 + (14 if unit_note else 0)
    sx = lambda v: x0 + (x1 - x0) * min(v, xmax) / xmax
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">',
         f'<rect width="{W}" height="{H}" fill="#ffffff"/>',
         f'<rect x="0.5" y="0.5" width="{W-1}" height="{H-1}" fill="none" stroke="#c8c8c8"/>',
         text(W / 2, 36, title, 21, INK, "middle")]
    if subtitle:
        o.append(text(W / 2, 60, subtitle, 12.5, MUTED, "middle"))
    plot_bottom = top + len(groups) * (gh + ggap)
    for t in ticks:
        X = sx(t)
        o.append(f'<line x1="{X:.1f}" y1="{top-8}" x2="{X:.1f}" y2="{plot_bottom}" stroke="{GRID}"/>')
        o.append(text(X, plot_bottom + 16, fmt(t), 11, MUTED, "middle"))
    if unit_note:
        o.append(text((x0 + x1) / 2, plot_bottom + 34, unit_note, 11, MUTED, "middle"))
    y = top
    for label, sub, vals, mk in groups:
        cy = y + gh / 2
        o.append(text(x0 - 12, cy + (0 if sub else 4), label, 12.5, INK, "end", "600"))
        if sub:
            o.append(text(x0 - 12, cy + 14, sub, 10.5, MUTED, "end"))
        for i, ((_, _, color), v) in enumerate(zip(series, vals)):
            by = y + i * (bar_h + gap)
            if v is None:
                o.append(text(x0 + 4, by + 11.5, "n/a", 10.5, MUTED))
                continue
            X = sx(v)
            o.append(f'<rect x="{x0}" y="{by}" width="{X-x0:.1f}" height="{bar_h}" fill="{color}"/>')
            lab = fmt(v)
            o.append(text(X + 5, by + 11.5, lab, 11.5, INK, weight="600" if i == 0 else "normal"))
            if i == 0 and mk:
                o.append(text(X + 5 + 7.2 * len(lab) + 8, by + 11.5, mk[0], 10.5, mk[1], weight="600"))
        y += gh + ggap
    o.append(f'<line x1="{x0}" y1="{top-8}" x2="{x0}" y2="{plot_bottom}" stroke="#8a8a8a"/>')
    if ref is not None:
        X = sx(ref)
        o.append(f'<line x1="{X:.1f}" y1="{top-8}" x2="{X:.1f}" y2="{plot_bottom}" stroke="#4d4d4d" '
                 f'stroke-dasharray="4 3"/>')
    ly = plot_bottom + (52 if unit_note else 40)
    for _, nm, color in series:
        o.append(f'<rect x="{x0}" y="{ly-10}" width="12" height="12" fill="{color}"/>')
        o.append(text(x0 + 20, ly, nm, 12, INK))
        ly += 22
    o.append(text(W / 2, H - 14, footer, 10.5, MUTED, "middle"))
    o.append("</svg>")
    (OUT / name).write_text("\n".join(o), encoding="utf-8")
    print("wrote", name)


def w(build):
    return B[build]["discharge_w"]


def hours(build):
    return CAP / w(build)


def hero():
    """Banner for the top of README.md. Every number is read from measurements.json."""
    W, H = 1200, 430
    vs_orig = (w("original") - w("layer")) / w("original") * 100
    vs_tex = (w("texture") - w("layer")) / w("texture") * 100
    tiles = [
        (f"{w('layer'):.1f} W", "battery discharge", "1080p60 YouTube playback", "one reading on battery", "#5ee08a"),
        (f"−{vs_orig:.0f}%", "vs original RustTube", f"{w('original'):.1f} W, same toolchain", "software rendering", "#5ee08a"),
        (f"−{vs_tex:.0f}%", "vs first GPU fork", f"{w('texture'):.0f} W or more", "texture redrawn by GPUI", "#5ee08a"),
        (f"{hours('layer'):.1f} h", "playback on a full charge", f"was {hours('original'):.1f} h · {CAP:.1f} Wh battery",
         "estimate: capacity ÷ discharge", "#7fb2ff"),
    ]
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">',
         '<defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">'
         '<stop offset="0" stop-color="#0b0f17"/><stop offset="0.62" stop-color="#161b2e"/>'
         '<stop offset="1" stop-color="#4a1414"/></linearGradient>'
         '<linearGradient id="bar" x1="0" x2="1"><stop offset="0" stop-color="#C0504D"/>'
         '<stop offset="1" stop-color="#ff9a5c"/></linearGradient></defs>',
         f'<rect width="{W}" height="{H}" rx="18" fill="url(#bg)"/>',
         '<rect x="56" y="58" width="6" height="96" rx="3" fill="url(#bar)"/>',
         text(80, 74, "RUSTTUBE 1.4.0  ·  AMD RYZEN AI 9 HX 370 (ZEN 5 + ZEN 5c)  ·  RADEON 890M  ·  WINDOWS 11", 13,
              "#8b98b5", weight="600", extra='letter-spacing="1.5"'),
         f'<text x="78" y="124" font-family="{FONT}" font-size="50"><tspan fill="#ffffff" font-weight="800">'
         f'RustTube Z5</tspan><tspan fill="#c9d1e3" font-weight="300" dx="14">Chromium’s video layer, in Rust</tspan></text>',
         text(80, 154, "DirectComposition video layer  ·  -C target-cpu=znver5  ·  ThinLTO  ·  clang + lld 23",
              17, "#c9d1e3")]
    tx, tw, gap = 56, 256, 20
    for i, (big, l1, l2, l3, color) in enumerate(tiles):
        x = tx + i * (tw + gap)
        o += [f'<rect x="{x}" y="190" width="{tw}" height="150" rx="12" fill="#ffffff" fill-opacity="0.06" '
              f'stroke="#ffffff" stroke-opacity="0.12"/>',
              text(x + 20, 248, big, 44, color, weight="800"),
              text(x + 20, 276, l1, 15, "#ffffff", weight="600"),
              text(x + 20, 297, l2, 14, "#c9d1e3"),
              text(x + 20, 323, l3, 12, "#8b98b5")]
    o.append(f'<text x="56" y="384" font-family="{FONT}" font-size="14.5"><tspan fill="#ffffff" font-weight="700">'
             'How:</tspan><tspan fill="#c9d1e3" dx="8">' + escape(
                 "video gets its own composition layer and swap chain, presented once per frame; "
                 "the UI is no longer redrawn for video.") + '</tspan></text>')
    o.append(text(56, 408, "Battery discharge rates, laptop on battery · one reading per build · same 1080p video",
                  12.5, "#8b98b5"))
    o.append("</svg>")
    (OUT / "0-hero.svg").write_text("\n".join(o), encoding="utf-8")
    print("wrote 0-hero.svg")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    hero()
    ids = [b for b, _, _ in BUILDS]

    def pct_vs_original(v, ref, lower_better):
        d = (ref - v) / ref * 100 if lower_better else (v - ref) / ref * 100
        return (f"▲ {abs(d):.0f}% better than original", GOOD) if d > 0 else (f"▼ {abs(d):.0f}% worse", BAD)

    # 1: runtime, longer is better
    hbar_chart(
        "1-runtime.svg", "Playback time on a full battery",
        f"1080p60 YouTube video · {CAP:.2f} Wh full-charge capacity ÷ measured discharge · longer is better",
        [("Estimated runtime", "hours of 1080p60 playback", [hours(b) for b in ids],
          pct_vs_original(hours("layer"), hours("original"), False))],
        10, ticks_for(10, 1), lambda v: f"{v:.1f} h",
        "Estimate from one discharge reading per build · dashed line = original RustTube · not a measured rundown",
        ref=hours("original"))

    # 2: discharge, shorter is better
    hbar_chart(
        "2-discharge.svg", "Battery discharge while playing 1080p60",
        "Same video, on battery · Windows discharge readout · shorter is better",
        [("Discharge", "watts, whole laptop", [w(b) for b in ids],
          pct_vs_original(w("layer"), w("original"), True))],
        18, ticks_for(18, 3), lambda v: f"{v:.1f} W",
        "One reading per build · dashed line = original RustTube · first GPU fork reported as 16 W or more",
        ref=w("original"))

    # 3: model vs measured, watts saved (or added)
    m = MODEL["dynamic_w"]
    rows = [
        ("Video layer vs", "first GPU fork (W saved)", m["texture"] - m["layer"], w("texture") - w("layer")),
        ("Video layer vs", "original (W saved)", m["original"] - m["layer"], w("original") - w("layer")),
        ("First GPU fork vs", "original (W added)", m["texture"] - m["original"], w("texture") - w("original")),
    ]
    hbar_chart(
        "3-model-vs-measured.svg", "What the power model predicted, and what was measured",
        "Watts between two builds at 1080p60 · model in docs/windows-video-layer-power-model.md",
        [(a, b, [p, q], None) for a, b, p, q in rows],
        9, ticks_for(9, 1), lambda v: f"{v:.1f} W",
        "Right direction for the layer; the model underrated the first GPU fork's cost and overrated the original's",
        series=PRED_VS_MEAS)

    # 4: modelled work per video frame
    pf = MODEL["per_frame"]
    hbar_chart(
        "4-memory-per-frame.svg", "Modelled memory traffic per video frame",
        "1080p source, player at 1680×945 physical pixels on a 2560×1600 panel · shorter is less work",
        [("DRAM traffic", "MB per frame", [pf["dram_mb"][b] for b in ids], None)],
        240, ticks_for(240, 40), lambda v: f"{v:.1f} MB",
        "Model estimate, not a counter · video decoding is the same in every build and left out")
    hbar_chart(
        "5-busy-per-frame.svg", "Modelled CPU and GPU time per video frame",
        "1080p source, player at 1680×945 physical pixels · a 60 fps frame lasts 16.7 ms · shorter is less work",
        [("CPU busy", "ms per frame", [pf["cpu_ms"][b] for b in ids], None),
         ("GPU 3D engine busy", "ms per frame", [pf["gpu_ms"][b] for b in ids], None)],
        8, ticks_for(8, 1), lambda v: f"{v:.2f} ms",
        "Model estimates, not counters · every busy burst also keeps the chip out of deep sleep for a while")

    # 6, 7: work before and after frames on demand
    od = DATA["on_demand"]
    hz = od["refresh_hz"]

    def groups(key):
        rows = []
        for s in od["states"]:
            new, old = s[key]["after"], s[key]["before"]
            cut = (old - new) / old * 100
            mark = "▼ over 99% less" if cut > 99 else f"▼ {cut:.0f}% less"
            rows.append((s["name"], s["note"], [new, old], (mark, GOOD)))
        return rows

    hbar_chart(
        "6-wakeups.svg", "How often RustTube wakes the processor",
        f"Thread wake-ups per second · screen at {hz} Hz, plugged in · shorter is better",
        groups("wakes_per_s"), 3500, ticks_for(3500, 500), lambda v: f"{v:,.0f}",
        "Counted, not estimated · tools/windows/measure-wakeups.ps1 · sound alone needs about 100 a second",
        series=ON_DEMAND)
    hbar_chart(
        "7-cpu-time.svg", "Processor time RustTube needs",
        f"Milliseconds of one core per second · screen at {hz} Hz, plugged in · shorter is better",
        groups("cpu_ms_per_s"), 120, ticks_for(120, 20), lambda v: f"{v:.1f} ms",
        "Exact cycle counter (QueryProcessCycleTime) · 10 ms per second = 1 % of one core",
        series=ON_DEMAND)


if __name__ == "__main__":
    main()
