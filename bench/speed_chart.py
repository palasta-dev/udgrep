"""Draws the README speed chart, docs/speed-light.svg and docs/speed-dark.svg.

Edit TIMES after a new benchmark.py run, then run: python bench/speed_chart.py
"""
from pathlib import Path

TITLE = "Seconds on 68,100 sentences (433k tokens), lower is better"
SERIES = ("grewpy 0.7.2", "udgrep 0.1")
TIMES = [  # step, grewpy seconds, udgrep seconds
    ("Load", 6.2, 0.39),
    ("Search every request", 55.6, 3.4),
    ("Count every request", 50.8, 1.5),
]
AXIS_MAX, AXIS_STEP = 60, 10

THEMES = {
    "light": dict(primary="#0b0b0b", secondary="#52514e", muted="#898781",
                  grid="#e1e0d9", base="#c3c2b7", series=("#eb6834", "#2a78d6")),
    "dark": dict(primary="#f0efec", secondary="#c3c2b7", muted="#898781",
                 grid="#2c2c2a", base="#383835", series=("#d95926", "#3987e5")),
}

W, LEFT, PLOT_W = 720, 180, 440
BAR, PAIR_GAP, GROUP_GAP = 16, 2, 24
TOP = 74


def bar(x, y, w, h, fill):
    """A bar square at the baseline with a 4px rounded end."""
    r = min(4, w / 2, h / 2)
    return (f'<path fill="{fill}" d="M{x},{y} h{w - r:.2f} a{r:.2f},{r:.2f} 0 0 1 {r:.2f},{r:.2f} '
            f'v{h - 2 * r:.2f} a{r:.2f},{r:.2f} 0 0 1 {-r:.2f},{r:.2f} h{-(w - r):.2f} z"/>')


def fmt(s):
    return f"{s:g} s"


def svg(t):
    group_h = 2 * BAR + PAIR_GAP
    plot_h = len(TIMES) * group_h + (len(TIMES) - 1) * GROUP_GAP
    H = TOP + plot_h + 44
    font = 'font-family="system-ui, -apple-system, Segoe UI, sans-serif"'
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" '
           f'viewBox="0 0 {W} {H}" {font} role="img" aria-label="{TITLE}">',
           f'<title>{TITLE}</title>',
           f'<text x="0" y="20" font-size="15" font-weight="600" fill="{t["primary"]}">{TITLE}</text>']
    lx = 0
    for name, color in zip(SERIES, t["series"]):
        out.append(f'<rect x="{lx}" y="36" width="12" height="12" rx="3" fill="{color}"/>')
        out.append(f'<text x="{lx + 18}" y="46.5" font-size="13" fill="{t["secondary"]}">{name}</text>')
        lx += 18 + len(name) * 7.5 + 20
    x = lambda s: LEFT + s / AXIS_MAX * PLOT_W
    for v in range(0, AXIS_MAX + 1, AXIS_STEP):
        stroke = t["base"] if v == 0 else t["grid"]
        out.append(f'<line x1="{x(v)}" y1="{TOP - 6}" x2="{x(v)}" y2="{TOP + plot_h + 6}" '
                   f'stroke="{stroke}" stroke-width="1"/>')
        out.append(f'<text x="{x(v)}" y="{TOP + plot_h + 24}" font-size="12" text-anchor="middle" '
                   f'fill="{t["muted"]}">{v} s</text>')
    for i, (step, slow, fast) in enumerate(TIMES):
        y = TOP + i * (group_h + GROUP_GAP)
        out.append(f'<text x="{LEFT - 14}" y="{y + group_h / 2 + 4.5}" font-size="13" '
                   f'text-anchor="end" fill="{t["primary"]}">{step}</text>')
        for j, (secs, color) in enumerate(zip((slow, fast), t["series"])):
            by = y + j * (BAR + PAIR_GAP)
            w = secs / AXIS_MAX * PLOT_W
            out.append(bar(LEFT, by, w, BAR, color))
            label = fmt(secs) if j == 0 else f"{fmt(secs)}, {slow / fast:.0f}x faster"
            weight = ' font-weight="600"' if j == 1 else ""
            out.append(f'<text x="{LEFT + w + 6:.2f}" y="{by + BAR - 3.5}" font-size="12"{weight} '
                       f'fill="{t["secondary"] if j == 0 else t["primary"]}">{label}</text>')
    out.append("</svg>")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    docs = Path(__file__).resolve().parent.parent / "docs"
    docs.mkdir(exist_ok=True)
    for name, theme in THEMES.items():
        (docs / f"speed-{name}.svg").write_text(svg(theme))
