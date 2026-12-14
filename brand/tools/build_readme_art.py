#!/usr/bin/env python3
"""Draws the README's three pictures (banner, flow, architecture) into docs/assets/readme/, and the landing page's
link preview into site/og.svg.

One dark card style for all three, matching the owner's GitHub profile: a near-black card, one accent used sparingly,
a soft violet glow from a corner, film grain and hairline borders. The accent is huddle's Lilac (Violet on a dark
background is only 3:1, see brand/README.md); Violet itself is only used for the glow.

    python3 brand/tools/build_readme_art.py
"""
from pathlib import Path
from xml.sax.saxutils import escape

OUT = Path(__file__).resolve().parents[2] / "docs" / "assets" / "readme"
LOGO = Path(__file__).resolve().parents[1] / "logo" / "huddle-horizontal-on-dark.svg"

BG = "#0B0B10"
FG = "#EDEBF5"
SUBTLE = "#A9A6B8"  # body copy
MUTED = "#6F6C80"  # labels, numbers
LINE = "rgba(237,235,245,0.10)"
FAINT = "rgba(237,235,245,0.035)"
ARROW = "rgba(237,235,245,0.30)"
LILAC = "#CBA6F7"
VIOLET = "#8839EF"

SANS = '-apple-system, BlinkMacSystemFont, "Segoe UI", "Helvetica Neue", Helvetica, Arial, sans-serif'
MONO = '"JetBrains Mono", "Cascadia Code", "SF Mono", Consolas, ui-monospace, Menlo, monospace'


def card(w, h, title, desc, body, glows, defs=""):
    """The shared card: background, corner glows, body, grain on top, hairline border."""
    glow_defs = "".join(
        f'<radialGradient id="g{i}" cx="{cx}" cy="{cy}" r="{r}" gradientUnits="userSpaceOnUse">'
        f'<stop offset="0" stop-color="{VIOLET}" stop-opacity="{o}"/>'
        f'<stop offset=".45" stop-color="{VIOLET}" stop-opacity="{o * 0.3:.3f}"/>'
        f'<stop offset="1" stop-color="{VIOLET}" stop-opacity="0"/></radialGradient>'
        for i, (cx, cy, r, o) in enumerate(glows)
    )
    glow_rects = "".join(f'<rect width="{w}" height="{h}" fill="url(#g{i})"/>' for i in range(len(glows)))
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" aria-labelledby="t d">
<title id="t">{escape(title)}</title>
<desc id="d">{escape(desc)}</desc>
<defs>
  <clipPath id="frame"><rect width="{w}" height="{h}" rx="16"/></clipPath>
  <filter id="grain" x="0" y="0" width="100%" height="100%">
    <feTurbulence type="fractalNoise" baseFrequency="0.9" numOctaves="2" stitchTiles="stitch"/>
    <feColorMatrix values="0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 0 0 0.55 0"/>
  </filter>
  <filter id="soft" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="18"/></filter>
  <marker id="arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
    <path d="M1 1L8 5L1 9" fill="none" stroke="{ARROW}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
  </marker>
  {glow_defs}
  {defs}
</defs>
<style>
  .sans{{font-family:{SANS}}}
  .mono{{font-family:{MONO}}}
  .ping{{transform-box:fill-box;transform-origin:center;animation:ping 2.4s cubic-bezier(0,0,.2,1) infinite}}
  @keyframes ping{{from{{transform:scale(1);opacity:.8}}to{{transform:scale(3.2);opacity:0}}}}
  @media (prefers-reduced-motion:reduce){{*{{animation:none!important}}}}
</style>
<g clip-path="url(#frame)">
  <rect width="{w}" height="{h}" fill="{BG}"/>
  {glow_rects}
  {body}
  <rect width="{w}" height="{h}" filter="url(#grain)" opacity="0.06"/>
</g>
<rect x=".5" y=".5" width="{w - 1}" height="{h - 1}" rx="16" fill="none" stroke="{LINE}"/>
</svg>
"""


def label(x, y, s, fill=MUTED, size=11, anchor="start", tracking=1.6):
    """Small uppercase mono label, the profile's section-label style."""
    return (f'<text class="mono" x="{x}" y="{y}" font-size="{size}" letter-spacing="{tracking}" '
            f'text-anchor="{anchor}" fill="{fill}">{escape(s.upper())}</text>')


def text(x, y, s, size=15, fill=SUBTLE, weight=400, cls="sans", anchor="start"):
    return (f'<text class="{cls}" x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" '
            f'text-anchor="{anchor}" fill="{fill}">{escape(s)}</text>')


def box(x, y, w, h, hot=False, rx=12):
    if hot:
        return (f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{VIOLET}" opacity=".35" filter="url(#soft)"/>'
                f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{BG}"/>'
                f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{VIOLET}" fill-opacity=".07" stroke="{LILAC}" stroke-opacity=".85"/>')
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{FAINT}" stroke="{LINE}"/>'


def dot(x, y, fill=LILAC, r=3.5, ping=False):
    p = f'<circle class="ping" cx="{x}" cy="{y}" r="{r}" fill="{fill}"/>' if ping else ""
    return f'{p}<circle cx="{x}" cy="{y}" r="{r}" fill="{fill}"/>'


def logo():
    """The on-dark horizontal lockup's two paths, as a group to place."""
    svg = LOGO.read_text("utf-8")
    start = svg.index('<g id="symbol"')
    return svg[start:svg.rindex("</svg>")]


def banner():
    w, h = 1280, 400
    lx = 72
    body = [
        label(lx, 84, "Claude Code plugin · Rust · local-first"),
        f'<g transform="translate({lx - 14} 104) scale(.56)">{logo()}</g>',
        text(lx, 282, "A personal scrum board and", 30, FG, 300),
        f'<text class="sans" x="{lx}" y="320" font-size="30" font-weight="300" fill="{FG}">stand-up assistant for Claude Code<tspan fill="{LILAC}">.</tspan></text>',
        f'<rect x="{lx}" y="342" width="64" height="2" fill="{LILAC}"/>',
    ]
    # the board: a hairline panel with three columns, one card just landed in done
    px, py, pw, ph = 704, 44, 512, 312
    body += [
        box(px, py, pw, ph, rx=14),
        dot(px + 28, py + 30, LILAC, 3.5),
        text(px + 42, py + 35, "huddle", 14, FG, 500, "mono"),
        dot(px + pw - 66, py + 30, LILAC, 3, ping=True),
        label(px + pw - 24, py + 34, "live", anchor="end"),
        f'<path d="M{px} {py + 56}H{px + pw}" stroke="{LINE}"/>',
    ]
    cols = [("doing", [("#12", "Payment webhook")]), ("review", [("#15", "Write API docs")]),
            ("done", [("#4", "Login page"), ("#7", "Session timeout")])]
    cw = 152
    for i, (name, cards) in enumerate(cols):
        cx = px + 24 + i * (cw + 12)
        body.append(label(cx, py + 86, f"{name}  {len(cards)}"))
        for j, (num, title) in enumerate(cards):
            cy = py + 100 + j * 64
            hot = name == "done" and j == 1
            body += [box(cx, cy, cw, 54, hot=hot, rx=10),
                     text(cx + 14, cy + 22, num, 11, LILAC if hot else MUTED, 400, "mono"),
                     text(cx + 14, cy + 42, title, 14, FG)]
    # done per day over 14 days, with the total beside it
    vals = [2, 3, 2, 4, 3, 5, 4, 6, 5, 7, 6, 8, 7, 9]
    sx, sy, sw, sh = px + 24, py + 292, 340, 60
    pts = [(sx + k * sw / (len(vals) - 1), sy - v / max(vals) * sh) for k, v in enumerate(vals)]
    line = " ".join(f"{x:.1f},{y:.1f}" for x, y in pts)
    area = f"M{sx},{sy} L" + " L".join(f"{x:.1f},{y:.1f}" for x, y in pts) + f" L{sx + sw},{sy} Z"
    body += [
        f'<path d="{area}" fill="url(#spark)"/>',
        f'<polyline points="{line}" fill="none" stroke="{LILAC}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>',
        dot(*pts[-1], LILAC, 3.5),
        text(px + pw - 24, py + 268, "71", 44, FG, 700, anchor="end"),
        label(px + pw - 24, py + 290, "done · 14 days", anchor="end"),
    ]
    spark = (f'<linearGradient id="spark" x1="0" y1="0" x2="0" y2="1">'
             f'<stop offset="0" stop-color="{LILAC}" stop-opacity=".28"/><stop offset="1" stop-color="{LILAC}" stop-opacity="0"/></linearGradient>')
    return card(w, h, "huddle: a personal scrum board and stand-up assistant for Claude Code",
                "The huddle logo and tagline on the left; on the right, a small terminal board with doing, review and done "
                "columns, the card that just landed in done highlighted, above a chart of tasks done over the last 14 days.",
                "\n  ".join(body), [(0, 0, 760, 0.38), (w, h, 620, 0.16)], spark)


def flow():
    w, h, pad = 1280, 330, 56
    steps = [
        ("Tell Claude", ['"I\'m blocked on #4,', 'waiting for design"'],
         '<rect x="0" y="2" width="30" height="24" rx="5"/><path d="M7 10l5 4-5 4M15 20h8"/>'),
        ("Claude moves it", ["move_task over MCP,", "one task at a time"],
         '<rect x="0" y="4" width="18" height="20" rx="4"/><path d="M24 14h12M31 8l6 6-6 6"/>'),
        ("Commits count", ["#12 starts a task,", "fixes #12 finishes it"],
         '<path d="M0 14h8M24 14h10"/><circle cx="16" cy="14" r="8"/>'),
        ("Logged as events", ["one local SQLite file,", "append-only log"],
         '<ellipse cx="15" cy="5" rx="14" ry="5"/><path d="M1 5v18c0 2.8 6.3 5 14 5s14-2.2 14-5V5M1 14c0 2.8 6.3 5 14 5s14-2.2 14-5"/>'),
        ("Stand-up, written", ["Yesterday · Today ·", "Blockers, facts only"],
         '<path d="M0 4h24M0 14h18M0 24h24"/><circle cx="32" cy="14" r="4"/>'),
    ]
    cw = (w - 2 * pad) / len(steps)
    body = [label(pad, 64, "How a day flows")]
    for i, (title, lines, icon) in enumerate(steps):
        x = pad + i * cw
        ix = x if i == 0 else x + 28
        last = i == len(steps) - 1
        if i:
            body.append(f'<path d="M{x:.1f} 108V246" stroke="{LINE}"/>')
            body.append(f'<circle cx="{x:.1f}" cy="150" r="13" fill="{BG}" stroke="{LINE}"/>'
                        f'<path d="M{x - 3:.1f} 145l5 5-5 5" fill="none" stroke="{LILAC}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>')
        body += [
            label(ix, 124, f"0{i + 1}", LILAC if last else MUTED, 12),
            f'<g transform="translate({ix:.1f} 140)" fill="none" stroke="{LILAC if last else SUBTLE}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{icon}</g>',
            text(ix, 206, title, 19, FG, 600),
            text(ix, 232, lines[0], 14.5), text(ix, 254, lines[1], 14.5),
        ]
    body += [
        f'<path d="M{pad} 280H{w - pad}" stroke="{LINE}"/>',
        dot(pad + 4, 302, LILAC, 3.5),
        text(pad + 20, 307, "Every change writes a row to the event log. The stand-up is built from those facts, and nothing else.", 15),
    ]
    return card(w, h, "How a day flows in huddle",
                "Five steps from left to right: you tell Claude what happened, Claude moves the task over MCP, your commits "
                "move tasks too, every change is logged to one local SQLite file, and the stand-up is written from those facts only.",
                "\n  ".join(body), [(0, 0, 640, 0.30), (w, h, 560, 0.14)])


def architecture():
    w, h = 1280, 480
    a = lambda d: f'<path d="{d}" fill="none" stroke="{ARROW}" stroke-width="1.4" marker-end="url(#arrow)"/>'
    a2 = lambda d: f'<path d="{d}" fill="none" stroke="{ARROW}" stroke-width="1.4" marker-start="url(#arrow)" marker-end="url(#arrow)"/>'
    dash = lambda x, y, ww, hh: f'<rect x="{x}" y="{y}" width="{ww}" height="{hh}" rx="14" fill="none" stroke="{LINE}" stroke-dasharray="4 6"/>'
    body = [
        label(56, 64, "Your machine"),
        text(196, 64, "network: a daily update check, and GitHub if you turn it on", 12, MUTED, cls="mono"),
        dash(316, 92, 600, 352),
        label(340, 124, "huddle binary · one process per command or session"),
    ]
    # who uses it
    for (x, y, hh, title, lines) in [(56, 144, 124, "You", ["in a terminal,", "and in git"]),
                                      (56, 292, 124, "Claude Code", ["scrum skill,", "MCP client, hooks"])]:
        body += [box(x, y, 200, hh), text(x + 24, y + 40, title, 19, FG, 600),
                 text(x + 24, y + 70, lines[0], 14.5), text(x + 24, y + 92, lines[1], 14.5)]
    # entry points
    entries = [("Terminal board", "huddle"), ("CLI, JSON out", "huddle add · move · facts"),
               ("MCP server", "huddle mcp"), ("Hooks", "hook commit · hook session")]
    for i, (title, sub) in enumerate(entries):
        y = 144 + i * 72
        body += [box(340, y, 248, 58, rx=10), text(360, y + 25, title, 15, FG, 600), text(360, y + 46, sub, 12, MUTED, cls="mono")]
        body.append(a(f"M598 {y + 29}H644"))
    for y in (173, 245):
        body.append(a(f"M258 {y - 0}H332"))
    for y in (317, 389):
        body.append(a(f"M258 {y}H332"))
    # the core
    bx, by, bw, bh = 654, 144, 238, 274
    body += [box(bx, by, bw, bh, hot=True), f'<rect x="{bx + 24}" y="{by + 24}" width="40" height="2" fill="{LILAC}"/>',
             text(bx + 24, by + 56, "board.rs", 20, LILAC, 600, "mono")]
    for i, s in enumerate(["every rule and check", "tasks, sprints, timers", "append-only event log", "facts and reports"]):
        body += [dot(bx + 28, by + 91 + i * 30, MUTED, 2.5), text(bx + 40, by + 96 + i * 30, s, 14.5)]
    body.append(label(bx + 24, by + bh - 24, "one place for the rules"))
    # storage and git
    for (y, title, l1, l2, mono2) in [(144, "scrum.db", "one SQLite file, WAL mode", "~/.local/share/huddle", True),
                                      (300, "Your git repos", "your commits feed stand-ups", "a commit hook moves tasks", False)]:
        body += [box(976, y, 248, 118), text(1000, y + 40, title, 19, FG, 600, "mono" if title == "scrum.db" else "sans"),
                 text(1000, y + 68, l1, 14.5), text(1000, y + 92, l2, 12.5 if mono2 else 14.5, MUTED if mono2 else SUBTLE, cls="mono" if mono2 else "sans")]
    body += [
        a2("M902 203H966"), label(934, 194, "r/w", anchor="middle", size=10),
        a("M902 359H966"), label(934, 350, "reads", anchor="middle", size=10),
        a("M1100 420V458H464V412"),
    ]
    return card(w, h, "How huddle fits together",
                "You and Claude Code reach huddle through four entry points: the terminal board, the CLI, the MCP server and "
                "two hooks. All of them call one core module, board.rs, which reads and writes one SQLite file and reads your "
                "git repos; a commit runs the post-commit hook. Everything runs on your machine; the only network calls are a "
                "daily check for a newer release and, if you turn it on, GitHub.",
                "\n  ".join(body), [(0, 0, 620, 0.26), (w, h, 640, 0.18)])


def og():
    """The landing page's link preview, 1200x630."""
    w, h, lx = 1200, 630, 88
    body = [
        label(lx, 112, "huddle.tam11a.dev · a Claude Code plugin", size=14),
        f'<g transform="translate({lx - 16} 142) scale(.5)">{logo()}</g>',
        text(lx, 354, "Your stand-up, written from", 52, FG, 700),
        f'<text class="sans" x="{lx}" y="418" font-size="52" font-weight="700" fill="{FG}">what <tspan fill="{LILAC}">actually happened</tspan>.</text>',
        f'<rect x="{lx}" y="452" width="64" height="2" fill="{LILAC}"/>',
        label(lx, 520, "local-first · one Rust binary · one SQLite file", size=14),
    ]
    return card(w, h, "huddle: your stand-up, written from what actually happened",
                "The huddle logo and the line: your stand-up, written from what actually happened.",
                "\n  ".join(body), [(0, 0, 900, 0.42), (w, h, 700, 0.2)])


if __name__ == "__main__":
    for name, draw in [("banner", banner), ("flow", flow), ("architecture", architecture)]:
        (OUT / f"{name}.svg").write_text(draw(), "utf-8")
        print(f"wrote docs/assets/readme/{name}.svg")
    # the landing page's preview: rsvg-convert -b "#0B0B10" site/og.svg -o site/og.png (link previews need a PNG)
    (OUT.parents[2] / "site" / "og.svg").write_text(og(), "utf-8")
    print("wrote site/og.svg")
