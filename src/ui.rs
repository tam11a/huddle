// Drawing the board: a btop-style dashboard with a little motion.
// Colours are Catppuccin Mocha on a near-black ground (dark) or Latte (light), in truecolor, 256 or 16 colours; NO_COLOR
// or the mono theme turns them off. The theme, background and colour depth come from the config file.
use crate::board::{self, STATUSES, Task, fmt_id, fmt_minutes};
use crate::config::{Kind, SPECS, Spec};
use crate::pick::{self, Offer, Pick};
use crate::time::{fmt_day, fmt_hm, fmt_when, hour, last_days, next_day, start_of_day};
use crate::tui::{
    Action, Board, Hit, PRIORITY, Prompt, Scroll, Settings, State, TaskPage, listed, screen_open, section_rows, selected, setting_items, setting_text, shown,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Axis, Bar, BarChart, BarGroup, Block, BorderType, Chart, Clear, Dataset, Gauge, GraphType, Padding, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

type Rgb = (u8, u8, u8);
const TEXT: Rgb = (205, 214, 244);
/// a touch lighter than Mocha's overlay1 (127, 132, 156), so it stays readable on the selected card too (TB-4)
const DIM: Rgb = (130, 135, 160);
const SUBTLE: Rgb = (69, 71, 90);
/// the selected card or row, and the track of a gauge
const SURFACE: Rgb = (40, 40, 58);
/// panels and overlays, a step above the background
const PANEL: Rgb = (20, 20, 30);
/// the background: the near-black of the README art and the website, #0B0B10
const BASE: Rgb = (11, 11, 16);
const RED: Rgb = (243, 139, 168);
const PEACH: Rgb = (250, 179, 135);
const YELLOW: Rgb = (249, 226, 175);
const GREEN: Rgb = (166, 227, 161);
const TEAL: Rgb = (148, 226, 213);
const BLUE: Rgb = (137, 180, 250);
const MAUVE: Rgb = (203, 166, 247);
const PINK: Rgb = (245, 194, 231);
const OVERLAY: Rgb = (147, 153, 178);
/// One colour per status, in STATUSES order.
const COLUMN: [Rgb; 7] = [TEAL, OVERLAY, BLUE, YELLOW, MAUVE, RED, GREEN];
const PRIO: [Rgb; 4] = [RED, PEACH, BLUE, DIM];
const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const INTRO: Duration = Duration::from_millis(1400);
const FLASH: Duration = Duration::from_millis(700);
const TOAST: Duration = Duration::from_secs(4);
const POP: Duration = Duration::from_millis(150);
const FRAME: Duration = Duration::from_millis(33);
const REPORT: Duration = Duration::from_millis(900);

pub struct View<'a> {
    pub now: i64,
    pub t: Instant,
    pub file: &'a str,
}

/// The light theme: each Mocha colour above and its Catppuccin Latte counterpart. Latte's own yellow, peach, green,
/// teal, pink, blue, subtext0 and overlay are too light for text on its base (yellow is 2.3:1), so those are
/// darkened, keeping their hue, until text reaches 4.5:1 on the base and 3:1 on the selection (TB-4, NFR-A11Y-4).
const LATTE: [(Rgb, Rgb); 15] = [
    (TEXT, (76, 79, 105)),
    (DIM, (104, 107, 128)),
    (SUBTLE, (188, 192, 204)),
    (SURFACE, (204, 208, 218)),
    (PANEL, (246, 247, 250)),
    (BASE, (239, 241, 245)),
    (RED, (210, 15, 57)),
    (PEACH, (185, 73, 8)),
    (YELLOW, (149, 95, 19)),
    (GREEN, (49, 123, 33)),
    (TEAL, (19, 120, 125)),
    (BLUE, (29, 98, 235)),
    (MAUVE, (136, 57, 239)),
    (PINK, (159, 80, 138)),
    (OVERLAY, (104, 107, 123)),
];

/// How many colours the terminal shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Depth {
    True,
    X256,
    X16,
}

/// The theme and colour depth, from the config file and the terminal.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    theme: &'static str,
    depth: Depth,
    /// `background = "terminal"`: the board paints no background of its own
    bare: bool,
}

/// "auto" is truecolor when COLORTERM says so or in Windows Terminal, else 256 colours (Terminal.app and older
/// consoles get xterm-256 colours rather than wrong ones).
fn depth(colors: &str, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Depth {
    match colors {
        "truecolor" => Depth::True,
        "256" => Depth::X256,
        "16" => Depth::X16,
        _ => {
            let colorterm = var("COLORTERM").map(|v| v.to_string_lossy().to_lowercase()).unwrap_or_default();
            if colorterm == "truecolor" || colorterm == "24bit" || var("WT_SESSION").is_some_and(|v| !v.is_empty()) { Depth::True } else { Depth::X256 }
        }
    }
}

fn look() -> Look {
    static LOOK: OnceLock<Look> = OnceLock::new();
    *LOOK.get_or_init(|| {
        let c = crate::config::get();
        Look { theme: c.theme, depth: depth(c.colors, |k| std::env::var_os(k)), bare: c.background == "terminal" }
    })
}

/// NO_COLOR, or the mono theme: no colour at all, and reverse video where colour carried the selection.
fn no_color() -> bool {
    static NO: OnceLock<bool> = OnceLock::new();
    *NO.get_or_init(|| std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) || look().theme == "mono")
}

/// The selected card or row is shown in reverse video, not by a background colour: with no colour, and in the light
/// theme in 16 colours, where the terminal's own greys are too close to its background to mark it (TB-3).
fn reverse_selection() -> bool {
    no_color() || reversed(look())
}

fn reversed(l: Look) -> bool {
    l.theme == "light" && l.depth == Depth::X16
}

/// A palette colour in the theme's own colours. Colours that aren't in the palette (blends) pass through.
fn tone(rgb: Rgb, theme: &str) -> Rgb {
    match theme {
        "light" => LATTE.iter().find(|(dark, _)| *dark == rgb).map_or(rgb, |(_, light)| *light),
        _ => rgb,
    }
}

/// A colour as the terminal can show it.
fn paint(rgb: Rgb, l: Look) -> Color {
    if l.depth == Depth::X16
        && l.theme == "light"
        && let Some(grey) = light16(rgb)
    {
        return grey;
    }
    let rgb = tone(rgb, l.theme);
    match l.depth {
        Depth::True => Color::Rgb(rgb.0, rgb.1, rgb.2),
        Depth::X256 => Color::Indexed(xterm256(rgb)),
        Depth::X16 => ansi16(rgb),
    }
}

/// The nearest of xterm's 256 colours: the 6×6×6 cube or the 24-step grey ramp, whichever is closer.
fn xterm256(rgb: Rgb) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| (0..6).min_by_key(|&i| (STEPS[i] - v as i32).abs()).unwrap_or(0);
    let (r, g, b) = (near(rgb.0), near(rgb.1), near(rgb.2));
    let dist = |c: (i32, i32, i32)| (c.0 - rgb.0 as i32).pow(2) + (c.1 - rgb.1 as i32).pow(2) + (c.2 - rgb.2 as i32).pow(2);
    let cube = (STEPS[r], STEPS[g], STEPS[b]);
    let k = ((rgb.0 as i32 + rgb.1 as i32 + rgb.2 as i32) / 3 - 8).clamp(0, 230) / 10;
    let k = (k..=(k + 1).min(23)).min_by_key(|&k| dist((8 + 10 * k, 8 + 10 * k, 8 + 10 * k))).unwrap_or(k);
    let grey = 8 + 10 * k;
    if dist((grey, grey, grey)) < dist(cube) { 232 + k as u8 } else { 16 + (36 * r + 6 * g + b) as u8 }
}

/// The nearest of the 16 ANSI colours by hue, so pastels keep their hue instead of all turning grey; greys go by
/// lightness. The terminal's own palette decides the exact shade.
fn ansi16(rgb: Rgb) -> Color {
    let (r, g, b) = (rgb.0 as f64 / 255.0, rgb.1 as f64 / 255.0, rgb.2 as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (chroma, light) = (max - min, (max + min) / 2.0);
    if chroma < 0.18 {
        return match light {
            l if l < 0.15 => Color::Black,
            l if l < 0.45 => Color::DarkGray,
            l if l < 0.8 => Color::Gray,
            _ => Color::White,
        };
    }
    let hue = if max == r {
        60.0 * ((g - b) / chroma)
    } else if max == g {
        60.0 * ((b - r) / chroma + 2.0)
    } else {
        60.0 * ((r - g) / chroma + 4.0)
    }
    .rem_euclid(360.0);
    let bright = light > 0.6;
    let pick = |dark: Color, lit: Color| if bright { lit } else { dark };
    match hue {
        h if !(15.0..330.0).contains(&h) => pick(Color::Red, Color::LightRed),
        h if h < 75.0 => pick(Color::Yellow, Color::LightYellow),
        h if h < 150.0 => pick(Color::Green, Color::LightGreen),
        h if h < 200.0 => pick(Color::Cyan, Color::LightCyan),
        h if h < 260.0 => pick(Color::Blue, Color::LightBlue),
        _ => pick(Color::Magenta, Color::LightMagenta),
    }
}

/// The light theme's greys in 16 colours, by what they do rather than how light they are: by lightness, text would
/// be grey on white and the selection white on white (TB-3). Black text, dark grey for dim text, light grey for
/// borders, and the bright white background.
fn light16(rgb: Rgb) -> Option<Color> {
    match rgb {
        TEXT => Some(Color::Black),
        DIM | OVERLAY => Some(Color::DarkGray),
        SUBTLE | SURFACE => Some(Color::Gray),
        PANEL | BASE => Some(Color::White),
        _ => None,
    }
}

fn c(rgb: Rgb) -> Color {
    if no_color() { Color::Reset } else { paint(rgb, look()) }
}

/// The background or a panel's, unless the terminal's own is to stay.
fn ground(rgb: Rgb) -> Style {
    if look().bare { Style::new() } else { Style::new().bg(c(rgb)) }
}

fn fg(rgb: Rgb) -> Style {
    Style::new().fg(c(rgb))
}

fn bold(rgb: Rgb) -> Style {
    fg(rgb).add_modifier(Modifier::BOLD)
}

/// A blend of two palette colours, in the theme's own colours.
fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let theme = look().theme;
    blend(tone(a, theme), tone(b, theme), t)
}

fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn gradient(text: &str, from: Rgb, to: Rgb) -> Vec<Span<'static>> {
    let n = (text.chars().count().max(2) - 1) as f64;
    text.chars().enumerate().map(|(i, ch)| Span::styled(ch.to_string(), bold(mix(from, to, i as f64 / n)))).collect()
}

fn chip(text: &str, color: Rgb) -> Span<'static> {
    let style = if no_color() { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new().fg(c(BASE)).bg(c(color)).add_modifier(Modifier::BOLD) };
    Span::styled(format!(" {text} "), style)
}

/// 0 → 1 over `span`, starting at `since`.
fn progress(t: Instant, since: Instant, span: Duration) -> f64 {
    (t.saturating_duration_since(since).as_secs_f64() / span.as_secs_f64()).min(1.0)
}

/// Fits text into `w` terminal cells, cutting between whole characters (a CJK character takes two cells, an
/// emoji with its modifiers is one grapheme) and ending with "…" when cut (T-15).
fn clip(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.into();
    }
    let mut out = String::new();
    let mut used = 0;
    for g in s.graphemes(true) {
        let gw = g.width();
        if used + gw + 1 > w {
            break;
        }
        out.push_str(g);
        used += gw;
    }
    if w > 0 {
        out.push('…');
    }
    out
}

/// Clips and pads text to exactly `w` cells, so list columns line up whatever the script.
fn pad(s: &str, w: usize) -> String {
    let s = clip(s, w);
    let fill = w.saturating_sub(s.width());
    s + &" ".repeat(fill)
}

/// The priority as a mark that doesn't need colour: urgent and high get letters (NFR-A11Y-2).
fn prio_mark(p: i64) -> &'static str {
    ["U ", "H ", "● ", "○ "][p.clamp(0, 3) as usize]
}

fn boxed(border: Style) -> Block<'static> {
    Block::bordered().border_type(BorderType::Rounded).border_style(border).style(ground(PANEL))
}

fn panel(title: String, color: Rgb) -> Block<'static> {
    boxed(fg(SUBTLE)).title_top(Span::styled(title, bold(color)))
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

/// How long the loop may sleep before the next frame: short while something moves.
pub fn next_frame(s: &State, t: Instant) -> Duration {
    let moving = s.intro.is_some()
        || s.flash.is_some_and(|(_, at)| progress(t, at, FLASH) < 1.0)
        || (!s.msg.is_empty() && progress(t, s.toast, TOAST) < 1.0)
        || (s.gauge - s.gauge_to).abs() > 0.002
        || s.grow < 1.0
        || s.standup_wait.is_some()
        || s.report.as_ref().is_some_and(|(_, at)| progress(t, *at, REPORT) < 1.0)
        || s.sprint_view.as_ref().is_some_and(|(_, at)| progress(t, *at, REPORT) < 1.0)
        || s.prompt.as_ref().is_some_and(|p| progress(t, p.opened, POP) < 1.0);
    if moving {
        FRAME
    } else if s.prompt.is_some() {
        Duration::from_millis(530)
    } else if s.focus.is_some() {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(60)
    }
}

pub fn draw(f: &mut Frame, s: &mut State, b: &Board, v: &View) {
    let area = f.area();
    f.render_widget(Block::new().style(ground(BASE)), area);
    if let Some(start) = s.intro {
        if v.t.saturating_duration_since(start) < INTRO {
            return intro(f, area, v.t.saturating_duration_since(start), v.now);
        }
        s.intro = None;
    }
    let (done, doing) = (b.done_today(), b.cols[board::col("doing")].len());
    s.gauge_to = if done + doing == 0 { 0.0 } else { done as f64 / (done + doing) as f64 };
    s.gauge = if (s.gauge_to - s.gauge).abs() < 0.002 { s.gauge_to } else { s.gauge + (s.gauge_to - s.gauge) * 0.2 };
    s.grow = (s.grow + 0.07).min(1.0);

    let roomy = area.height >= 24 && area.width >= 90;
    let [head, body, info, foot] =
        Layout::vertical([Constraint::Length(3), Constraint::Fill(1), Constraint::Length(if roomy { 9 } else { 0 }), Constraint::Length(1)]).areas(area);
    let cols = shown(b, s, v.now);
    let sel = selected(s, &cols);
    let mut hits = vec![];
    header(f, head, s, b, v, &mut hits);
    if s.list {
        list_view(f, body, s, &cols, v, sel.as_ref().map(|t| t.id), &mut hits);
    } else {
        columns(f, body, s, &cols, v, sel.as_ref().map(|t| t.id), &mut hits);
    }
    if roomy {
        let [detail, chart, projects] = Layout::horizontal([Constraint::Fill(3), Constraint::Fill(3), Constraint::Fill(2)]).areas(info);
        task_panel(f, detail, sel.as_ref(), v.now);
        chart_panel(f, chart, s.grow, b, v.now);
        project_panel(f, projects, b);
    }
    footer(f, foot, s, v.t, &mut hits);
    // only what is on top can be clicked
    if screen_open(s) || s.prompt.is_some() {
        hits.clear();
    }
    let sc = &mut s.scroll;
    if s.help {
        help(f, area, &s.errors, s.focus_length, sc);
    }
    if let Some(at) = s.settings {
        settings(f, area, at, s.update.as_deref(), s.preview.as_ref(), sc, if s.prompt.is_none() { Some(&mut hits) } else { None });
    }
    if let Some(sd) = &s.standup {
        standup(f, area, sd, sc);
    } else if s.standup_wait.is_some() {
        let lines = vec![Line::styled("  reading your commits…", fg(DIM))];
        let (r, block) = overlay(f, centered(area, 40, 4), "stand-up", "q closes", BLUE);
        scrolling(f, r, block, lines, sc);
    }
    if let Some((r, at)) = &s.report {
        report(f, area, b, r, *at, v, sc);
    }
    if let Some((sp, at)) = &s.sprint_view {
        sprint_screen(f, area, sp, *at, v.t, sc);
    }
    if let Some(p) = &s.task_page {
        task_page(f, area, p, v.now, sc);
    }
    if let Some(p) = &s.prompt {
        prompt(f, area, p, s.project.as_deref(), v, &mut hits);
    }
    s.hits = hits;
}

fn header(f: &mut Frame, area: Rect, s: &State, b: &Board, v: &View, hits: &mut Vec<(Rect, Hit)>) {
    let today = start_of_day(v.now);
    let tomorrow = next_day(today);
    let open: Vec<&Task> = b.cols.iter().flatten().filter(|t| t.status != "done").collect();
    let overdue = open.iter().filter(|t| t.due_at.is_some_and(|d| d < today)).count();
    let due = open.iter().filter(|t| t.due_at.is_some_and(|d| d >= today && d < tomorrow)).count();
    let (done, doing) = (b.done_today(), b.cols[board::col("doing")].len());
    let live = if next_frame(s, v.t) == FRAME { SPIN[(v.t.saturating_duration_since(s.started).as_millis() / 80 % 10) as usize] } else { "●" };

    let block = boxed(fg(SUBTLE))
        .title_top(Line::from([vec![Span::raw(" ")], gradient("◆ huddle", PINK, BLUE), vec![Span::raw(" ")]].concat()))
        .title_top(Line::from(vec![Span::styled(format!(" {live} live "), fg(GREEN)), Span::styled(format!("· {} ", fmt_when(v.now)), fg(DIM))]).right_aligned());
    let mut filters = vec![];
    let typing = s.prompt.as_ref().filter(|p| matches!(p.action, Action::Search)).map(|p| p.value.as_str());
    if let Some(text) = typing.or((!s.filter.is_empty()).then_some(s.filter.as_str())) {
        filters.push(Span::styled(format!(" / {text} "), bold(PINK)));
    }
    if let Some(p) = &s.project {
        let text = if p == pick::NONE { " no project ".into() } else { format!(" @{p} ") };
        filters.push(Span::styled(text, bold(TEAL)));
    }
    if s.list {
        filters.push(Span::styled(" list view ", bold(BLUE)));
    }
    // with none on, it says there is a project filter and which key opens it
    let idle = filters.is_empty();
    if idle && !b.projects.is_empty() {
        filters.push(Span::styled(" P all projects ", fg(DIM)));
    } else if !idle {
        filters.push(Span::styled("esc clears ", fg(DIM)));
    }
    let mut x = (area.right() as usize).saturating_sub(1 + filters.iter().map(Span::width).sum::<usize>());
    for (i, sp) in filters.iter().enumerate() {
        let key = match () {
            _ if idle || (s.project.is_some() && i == usize::from(typing.is_some() || !s.filter.is_empty())) => "P",
            _ if i + 1 == filters.len() => "escape",
            _ if s.list && i + 2 == filters.len() => "tab",
            _ => "/",
        };
        hits.push((Rect { x: x as u16, y: area.bottom().saturating_sub(1), width: sp.width() as u16, height: 1 }, Hit::Key(key)));
        x += sp.width();
    }
    let block = if filters.is_empty() { block } else { block.title_bottom(Line::from(filters).right_aligned()) };
    let inner = block.inner(area);
    f.render_widget(block, area);

    // the gauge gives up room on a narrow screen, down to 12 cells, so the counts beside it stay readable (TB-9)
    let [left, right] = Layout::horizontal([Constraint::Fill(1), Constraint::Length((inner.width / 4).clamp(12, 30))]).spacing(2).areas(inner);
    let tone = |n: usize, color| if n > 0 { color } else { DIM };
    let counts = [
        vec![Span::styled(format!(" {} open", open.len()), bold(TEXT))],
        vec![Span::styled("   ● ", fg(tone(overdue, RED))), Span::styled(format!("{overdue} overdue"), fg(tone(overdue, RED)))],
        vec![Span::styled("   ● ", fg(tone(due, YELLOW))), Span::styled(format!("{due} due today"), fg(tone(due, YELLOW)))],
        vec![Span::styled("   ✔ ", fg(tone(done, GREEN))), Span::styled(format!("{done} done today"), fg(tone(done, GREEN)))],
    ];
    let sprints = b.sprints.iter().take(2).map(|sp| {
        let (name, unit) = (sp["name"].as_str().unwrap_or(""), sp["unit"].as_str().unwrap_or(""));
        vec![if sp["state"] == "over" {
            // ended but nobody closed it: say so, so it doesn't look like it's still running
            Span::styled(format!("   ◆ {name} {}/{} {unit} · over", sp["done"], sp["scope"]), bold(PEACH))
        } else {
            Span::styled(format!("   ◆ {name} {}/{} {unit} · {}d left", sp["done"], sp["scope"], sp["days_left"]), bold(MAUVE))
        }]
    });
    let file = (!v.file.is_empty()).then(|| vec![Span::styled(format!("   {}", v.file), fg(DIM))]);
    // items in order of importance, as many as fit: a count shows whole or not at all, and the first sprint or the
    // file that doesn't fit ends in "…" if there's room for a few words of it
    let mut stats: Vec<Span> = vec![];
    let mut room = left.width as usize;
    for (i, item) in counts.into_iter().chain(sprints).chain(file).enumerate() {
        let w: usize = item.iter().map(Span::width).sum();
        if w <= room || i == 0 {
            room = room.saturating_sub(w);
            stats.extend(item);
            continue;
        }
        if i >= 4 && room >= 12 {
            stats.extend(item.into_iter().map(|sp| Span::styled(clip(&sp.content, room), sp.style)));
        }
        break;
    }
    f.render_widget(Paragraph::new(Line::from(stats)), left);
    // the focus session shows while its own timer runs; a timer started by Claude or `huddle start` shows too, and
    // replaces the focus at once when it stopped the focus's timer (TB-6)
    let focus = s.focus.as_ref().filter(|fo| b.timer.as_ref().is_some_and(|(id, _, _)| *id == fo.id));
    let gauge = match (focus, &b.timer) {
        (None, Some((id, at, title))) => Gauge::default()
            .ratio(s.gauge.clamp(0.0, 1.0))
            .use_unicode(true)
            .label(format!("⧗ {} on {} {}", fmt_minutes((v.now - at).max(0)), fmt_id(*id), title))
            .gauge_style(Style::new().fg(c(PEACH)).bg(c(SURFACE))),
        (fo, _) => match fo {
            Some(fo) => {
                let gone = v.t.saturating_duration_since(fo.started).min(fo.length);
                let left = (fo.length - gone).as_secs();
                let ring = ["○", "◔", "◑", "◕", "●"][(progress(v.t, fo.started, fo.length) * 4.0) as usize];
                Gauge::default()
                    .ratio(progress(v.t, fo.started, fo.length))
                    .use_unicode(true)
                    .label(format!("{ring} {:02}:{:02} focus {}", left / 60, left % 60, fmt_id(fo.id)))
                    .gauge_style(Style::new().fg(c(PEACH)).bg(c(SURFACE)))
            }
            None => Gauge::default()
                .ratio(s.gauge.clamp(0.0, 1.0))
                .use_unicode(true)
                .label(format!("today {done}/{}", done + doing))
                .gauge_style(Style::new().fg(c(GREEN)).bg(c(SURFACE))),
        },
    };
    f.render_widget(gauge, right);
}

/// Below this many columns six full columns are too narrow to read, so some fold up.
const NARROW: u16 = 90;

/// Which columns fold to a thin strip (name and count): on a narrow screen, inbox, backlog, done and any empty column,
/// but never the selected one.
fn folded(width: u16, cols: &[Vec<Task>], col: usize) -> Vec<bool> {
    let quiet = [board::col("inbox"), board::col("backlog"), board::col("done")];
    (0..cols.len()).map(|i| width < NARROW && i != col && (quiet.contains(&i) || cols[i].is_empty())).collect()
}

/// An empty inbox takes no room at all unless it's selected (← from backlog), so a board that doesn't use it looks
/// as it always did.
fn hidden(cols: &[Vec<Task>], col: usize, i: usize) -> bool {
    i == board::col("inbox") && i != col && cols[i].is_empty()
}

/// A folded column: its name written downwards and its count, in a strip three cells wide.
fn folded_column(f: &mut Frame, area: Rect, i: usize, n: usize) {
    let color = COLUMN[i];
    let block = boxed(fg(SUBTLE));
    let mut lines: Vec<Line> = STATUSES[i].chars().map(|ch| Line::styled(ch.to_string(), fg(color))).collect();
    lines.extend([Line::raw(""), Line::styled(n.to_string(), bold(TEXT))]);
    f.render_widget(Paragraph::new(lines).centered().block(block), area);
}

fn columns(f: &mut Frame, area: Rect, s: &State, cols: &[Vec<Task>], v: &View, sel: Option<i64>, hits: &mut Vec<(Rect, Hit)>) {
    let today = start_of_day(v.now);
    let tomorrow = next_day(today);
    let fold = folded(area.width, cols, s.col);
    let size = |i: usize| match (hidden(cols, s.col, i), fold[i]) {
        (true, _) => Constraint::Length(0),
        (_, true) => Constraint::Length(5),
        _ => Constraint::Fill(1),
    };
    let areas = Layout::horizontal((0..cols.len()).map(size)).split(area);
    for (i, col) in cols.iter().enumerate() {
        if hidden(cols, s.col, i) {
            continue;
        }
        hits.push((areas[i], Hit::Column(i)));
        if fold[i] {
            folded_column(f, areas[i], i, col.len());
            continue;
        }
        let (on, color) = (i == s.col, COLUMN[i]);
        let mut block = boxed(if on { bold(color) } else { fg(SUBTLE) }).title_top(Line::from(vec![
            Span::styled(" ● ", fg(color)),
            Span::styled(if i == board::col("done") && s.done_week { "done · 7 days" } else { STATUSES[i] }, if on { bold(color) } else { fg(TEXT) }),
            Span::styled(format!(" {} ", col.len()), fg(DIM)),
        ]));
        let inner = block.inner(areas[i]);
        let fits = (inner.height / 2).max(1) as usize;
        let top = if on { (s.rows[i] as usize + 1).saturating_sub(fits) } else { 0 };
        if col.len() > top + fits {
            block = block.title_bottom(more(col.len() - top - fits));
        }
        f.render_widget(block, areas[i]);
        if col.is_empty() {
            let hint = if on { "press a to add" } else { "·" };
            let row = Rect { y: inner.y + inner.height / 2, height: 1.min(inner.height), ..inner };
            f.render_widget(Paragraph::new(Span::styled(hint, fg(DIM))).centered(), row);
            continue;
        }
        for (r, t) in col.iter().skip(top).take(fits).enumerate() {
            let rect = Rect { y: inner.y + 2 * r as u16, height: 2.min(inner.height.saturating_sub(2 * r as u16)), ..inner };
            hits.push((rect, Hit::Task(t.id)));
            f.render_widget(card(t, color, sel == Some(t.id), s.flash, v.t, today, tomorrow, inner.width as usize), rect);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a card needs the task, its colour, selection, flash state and clock, and the width; a struct for one call site adds noise"
)]
fn card(t: &Task, color: Rgb, selected: bool, flash: Option<(i64, Instant)>, now: Instant, today: i64, tomorrow: i64, w: usize) -> Paragraph<'static> {
    let rest = if selected { SURFACE } else { PANEL };
    let bg = match flash {
        Some((id, at)) if id == t.id && progress(now, at, FLASH) < 1.0 => Some(mix(mix(color, PANEL, 0.35), rest, progress(now, at, FLASH))),
        _ => selected.then_some(SURFACE),
    };
    let bar = Span::styled(if selected { "▌" } else { " " }, fg(color));
    let id = fmt_id(t.id);
    let done = t.status == "done";
    let title_style = if done {
        fg(DIM).add_modifier(Modifier::CROSSED_OUT)
    } else if selected {
        bold(TEXT)
    } else {
        fg(TEXT)
    };
    let first = Line::from(vec![
        bar.clone(),
        Span::styled(if done { "✔ " } else { prio_mark(t.priority) }, fg(if done { GREEN } else { PRIO[t.priority as usize] })),
        Span::styled(format!("{id} "), fg(DIM)),
        Span::styled(clip(&t.title, w.saturating_sub(4 + id.len())), title_style),
    ]);
    let mut meta = vec![bar, Span::raw("  ")];
    if let Some(d) = t.due_at {
        let (label, tone) = if d < today {
            (format!("! {}", fmt_day(d)), RED)
        } else if d < tomorrow {
            (format!("today {}", fmt_hm(d)), YELLOW)
        } else {
            (fmt_day(d), DIM)
        };
        meta.push(Span::styled(format!("◷ {label}  "), fg(if done { DIM } else { tone })));
    }
    if let Some(r) = t.blocked_reason.as_ref().filter(|r| !r.is_empty()) {
        meta.push(Span::styled(format!("⊘ {r}  "), fg(RED)));
    }
    if let Some(pts) = t.points {
        meta.push(Span::styled(format!("{pts}p "), bold(MAUVE)));
    }
    if t.subtasks.1 > 0 {
        meta.push(Span::styled(format!("☐{}/{} ", t.subtasks.0, t.subtasks.1), fg(BLUE)));
    }
    if t.spent > 0 {
        meta.push(Span::styled(format!("⧗{} ", fmt_minutes(t.spent)), fg(PEACH)));
    }
    if t.recur.is_some() {
        meta.push(Span::styled("↻ ", fg(GREEN)));
    }
    if let Some(p) = &t.project {
        meta.push(Span::styled(format!("@{p} "), fg(TEAL)));
    }
    for tag in &t.tags {
        meta.push(Span::styled(format!("#{tag} "), fg(PINK)));
    }
    let p = Paragraph::new(vec![first, Line::from(meta)]);
    match bg {
        _ if reverse_selection() && selected => p.style(Style::new().add_modifier(Modifier::REVERSED)),
        Some(bg) => p.style(Style::new().bg(c(bg))),
        None => p,
    }
}

/// Every shown task as one list, most urgent first.
fn list_view(f: &mut Frame, area: Rect, s: &State, cols: &[Vec<Task>], v: &View, sel: Option<i64>, hits: &mut Vec<(Rect, Hit)>) {
    let today = start_of_day(v.now);
    let tomorrow = next_day(today);
    let all = listed(cols);
    let block = boxed(bold(BLUE)).title_top(Line::from(vec![Span::styled(" ≡ all tasks ", bold(BLUE)), Span::styled(format!("{} ", all.len()), fg(DIM))]));
    let inner = block.inner(area);
    let fits = inner.height.saturating_sub(1) as usize;
    let top = (s.list_row.max(0) as usize + 1).saturating_sub(fits);
    let block = if all.len() > top + fits { block.title_bottom(more(all.len() - top - fits)) } else { block };
    f.render_widget(block, area);
    // marks, status and id take 23 cells, a project 13 and the due date 19 ("! Wed 30 Dec, 22:59"); on a narrow screen the project goes,
    // then the due date, so the title keeps room to be read (TB-8)
    let room = |project: bool, due: bool| (inner.width as usize).saturating_sub(23 + if project { 13 } else { 0 } + if due { 19 } else { 0 });
    let show_project = room(true, true) >= 23;
    let show_due = show_project || room(false, true) >= 16;
    let title_w = room(show_project, show_due);
    let mut head = format!("   {:<9}  {:<6} {:<w$}  ", "status", "id", "title", w = title_w);
    if show_project {
        head += &format!("{:<12} ", "project");
    }
    if show_due {
        head += "due";
    }
    let mut lines = vec![Line::styled(head, fg(DIM))];
    for (r, t) in all.iter().skip(top).take(fits).enumerate() {
        hits.push((Rect { y: inner.y + 1 + r as u16, height: 1, ..inner }, Hit::Task(t.id)));
        let on = sel == Some(t.id);
        let i = STATUSES.iter().position(|x| *x == t.status).unwrap_or(0);
        let due = t.due_at.map(|d| {
            let tone = if t.status == "done" {
                DIM
            } else if d < today {
                RED
            } else if d < tomorrow {
                YELLOW
            } else {
                DIM
            };
            Span::styled(if tone == RED { format!("! {}", fmt_when(d)) } else { fmt_when(d) }, fg(tone))
        });
        let mut spans = vec![
            Span::styled(if on { "▌" } else { " " }, fg(COLUMN[i])),
            Span::styled(if t.status == "done" { "✔ " } else { prio_mark(t.priority) }, fg(if t.status == "done" { GREEN } else { PRIO[t.priority as usize] })),
            Span::styled(format!("{:<9}  ", t.status), fg(COLUMN[i])),
            Span::styled(format!("{:<6} ", fmt_id(t.id)), fg(DIM)),
            Span::styled(format!("{}  ", pad(&t.title, title_w)), if on { bold(TEXT) } else { fg(TEXT) }),
        ];
        if show_project {
            spans.push(Span::styled(format!("{} ", pad(t.project.as_deref().unwrap_or(""), 12)), fg(TEAL)));
        }
        spans.extend(due.filter(|_| show_due));
        let line = Line::from(spans);
        // under NO_COLOR (and the light theme in 16 colours) the selected row is reverse video, not a background (T-16)
        lines.push(if !on {
            line
        } else if reverse_selection() {
            line.style(Style::new().add_modifier(Modifier::REVERSED))
        } else {
            line.style(Style::new().bg(c(SURFACE)))
        });
    }
    if all.is_empty() {
        lines.push(Line::styled("   nothing matches · esc clears the filters", fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn task_panel(f: &mut Frame, area: Rect, t: Option<&Task>, now: i64) {
    let Some(t) = t else {
        let p = Paragraph::new(Span::styled("nothing selected · press a to add a task", fg(DIM)));
        return f.render_widget(p.block(panel(" task ".into(), MAUVE).padding(Padding::horizontal(1))), area);
    };
    let i = STATUSES.iter().position(|s| *s == t.status).unwrap_or(0);
    let p = t.priority as usize;
    let mut lines = vec![
        Line::from(vec![Span::styled(format!("{} ", fmt_id(t.id)), fg(DIM)), Span::styled(t.title.clone(), bold(TEXT))]),
        Line::from(vec![chip(&t.status, COLUMN[i]), Span::raw(" "), chip(PRIORITY[p], PRIO[p])]),
    ];
    let mut meta = vec![];
    if let Some(d) = t.due_at {
        meta.push(Span::styled(format!("◷ due {}   ", fmt_when(d)), fg(if d < start_of_day(now) && t.status != "done" { RED } else { TEXT })));
    }
    if let Some(pr) = &t.project {
        meta.push(Span::styled(format!("@{pr}"), fg(TEAL)));
    }
    if !meta.is_empty() {
        lines.push(Line::from(meta));
    }
    if let Some(r) = t.blocked_reason.as_ref().filter(|r| !r.is_empty()) {
        lines.push(Line::styled(format!("⊘ blocked: {r}"), fg(RED)));
    }
    if !t.waiting_on.is_empty() {
        lines.push(Line::styled(format!("⧗ waiting on {}", waits(&t.waiting_on)), fg(YELLOW)));
    }
    if !t.criteria.is_empty() {
        let all = t.met() == t.criteria.len();
        lines.push(Line::styled(format!("☑ {}/{} criteria met", t.met(), t.criteria.len()), fg(if all { GREEN } else { YELLOW })));
    }
    let mut more = vec![];
    if let Some(sp) = &t.sprint {
        more.push(Span::styled(format!("◆ {sp}   "), fg(MAUVE)));
    }
    if let Some(pts) = t.points {
        more.push(Span::styled(format!("{pts} points   "), fg(MAUVE)));
    }
    if t.subtasks.1 > 0 {
        more.push(Span::styled(format!("☐ {}/{} subtasks   ", t.subtasks.0, t.subtasks.1), fg(BLUE)));
    }
    if let Some(p) = t.parent_id {
        more.push(Span::styled(format!("↳ subtask of {}   ", fmt_id(p)), fg(BLUE)));
    }
    if t.spent > 0 {
        more.push(Span::styled(format!("⧗ {} tracked   ", fmt_minutes(t.spent)), fg(PEACH)));
    }
    if let Some(r) = &t.recur {
        more.push(Span::styled(format!("↻ {r}   "), fg(GREEN)));
    }
    if !t.tags.is_empty() {
        more.push(Span::styled(t.tags.iter().map(|g| format!("#{g}")).collect::<Vec<_>>().join(" "), fg(PINK)));
    }
    if !more.is_empty() {
        lines.push(Line::from(more));
    }
    lines.extend(t.description.lines().map(|l| Line::styled(l.to_string(), fg(DIM))));
    let block = panel(format!(" {} ", fmt_id(t.id)), COLUMN[i]).padding(Padding::horizontal(1));
    let p = Paragraph::new(lines).wrap(Wrap { trim: true });
    let inner = block.inner(area);
    let cut = p.line_count(inner.width).saturating_sub(inner.height as usize);
    let block = if cut > 0 { block.title_bottom(Line::from(Span::styled(format!(" ↓ {cut} more · enter shows all "), fg(DIM))).right_aligned()) } else { block };
    f.render_widget(p.block(block), area);
}

fn chart_panel(f: &mut Frame, area: Rect, grow: f64, b: &Board, now: i64) {
    let n = b.per_day.len().max(1);
    let total: u64 = b.per_day.iter().sum();
    let max = b.per_day.iter().copied().max().unwrap_or(0).max(1);
    let gap = 1;
    let width = ((area.width.saturating_sub(2) as usize + gap) / n).saturating_sub(gap).max(1) as u16;
    let days = last_days(n, now);
    let bars: Vec<Bar> = b
        .per_day
        .iter()
        .zip(&days)
        .enumerate()
        .map(|(i, (&d, &day))| {
            let tone = mix(TEAL, GREEN, i as f64 / (n - 1).max(1) as f64);
            let label: String = fmt_day(day).chars().take(if width >= 2 { 2 } else { 1 }).collect();
            Bar::default()
                .value((d as f64 * grow).round() as u64)
                .text_value(if d > 0 && width >= 2 { d.to_string() } else { String::new() })
                .label(Line::styled(label, fg(if i == n - 1 { TEXT } else { DIM })))
                .style(fg(tone))
                .value_style(Style::new().fg(c(BASE)).bg(c(tone)).add_modifier(Modifier::BOLD))
        })
        .collect();
    let chart = BarChart::default()
        .block(panel(format!(" done · last {n} days · {total} "), GREEN))
        .data(BarGroup::default().bars(&bars))
        .bar_width(width)
        .bar_gap(gap as u16)
        .max(max);
    f.render_widget(chart, area);
}

fn project_panel(f: &mut Frame, area: Rect, b: &Board) {
    let block = panel(" projects · this week ".into(), TEAL).padding(Padding::horizontal(1));
    if b.projects.is_empty() {
        let lines = vec![Line::styled("no projects yet", fg(DIM)), Line::styled("huddle project add <slug>", fg(DIM))];
        return f.render_widget(Paragraph::new(lines).block(block), area);
    }
    let most = b.projects.iter().map(|p| p.open).max().unwrap_or(0).max(1);
    let name_w = b.projects.iter().map(|p| p.slug.width()).max().unwrap_or(0).min(12);
    let lines: Vec<Line> = b
        .projects
        .iter()
        .map(|p| {
            let filled = ((p.open as f64 / most as f64) * 6.0).ceil() as usize;
            Line::from(vec![
                Span::styled(format!("{} ", pad(&p.slug, name_w)), fg(TEAL)),
                Span::styled("▰".repeat(filled), fg(BLUE)),
                Span::styled("▱".repeat(6 - filled), fg(SUBTLE)),
                Span::styled(format!(" {} open", p.open), fg(TEXT)),
                Span::styled(format!(" · {} done", p.done), fg(GREEN)),
            ])
        })
        .collect();
    let cut = lines.len().saturating_sub(block.inner(area).height as usize);
    let block = if cut > 0 { block.title_bottom(more(cut)) } else { block };
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// The "↓ N more" marker for the bottom border of anything cut short.
fn more(n: usize) -> Line<'static> {
    Line::from(Span::styled(format!(" ↓ {n} more "), fg(DIM))).right_aligned()
}

/// Draws lines in a box that scrolls: clamps the offset to the content, marks what's cut below ("↓ N more")
/// and puts a scrollbar on the right border when anything is cut.
fn scrolling(f: &mut Frame, area: Rect, block: Block<'static>, lines: Vec<Line<'static>>, sc: &mut Scroll) {
    let inner = block.inner(area);
    let p = Paragraph::new(lines).wrap(Wrap { trim: false });
    let (total, h) = (p.line_count(inner.width), inner.height as usize);
    sc.height = h;
    sc.top = sc.top.min(total.saturating_sub(h));
    let below = total.saturating_sub(sc.top + h);
    let block = if below > 0 { block.title_bottom(Line::from(Span::styled(format!(" ↓ {below} more "), fg(DIM))).left_aligned()) } else { block };
    f.render_widget(p.scroll((sc.top as u16, 0)).block(block), area);
    if total > h {
        let mut st = ScrollbarState::new(total - h + 1).position(sc.top).viewport_content_length(h);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight).begin_symbol(None).end_symbol(None).track_style(fg(SUBTLE)).thumb_style(fg(DIM));
        f.render_stateful_widget(bar, area.inner(Margin { vertical: 1, horizontal: 0 }), &mut st);
    }
}

/// The keys shown at the bottom, and how early each goes when there isn't room: help and the command palette, which
/// lead to all the others, stay longest.
const FOOT: [(&str, &str, u8); 18] = [
    ("?", "help", 0),
    (":", "commands", 1),
    ("enter", "open", 5),
    ("a", "add", 2),
    ("/", "search", 3),
    ("P", "project", 7),
    ("d", "done", 6),
    ("< >", "move", 8),
    ("b", "block", 9),
    ("p -", "priority", 16),
    ("f", "focus", 13),
    ("u", "undo", 10),
    ("tab", "list", 14),
    ("s", "stand-up", 11),
    ("r", "report", 15),
    ("S", "sprint", 17),
    (",", "settings", 12),
    ("q", "quit", 4),
];

fn footer(f: &mut Frame, area: Rect, s: &State, t: Instant, hits: &mut Vec<(Rect, Hit)>) {
    let age = progress(t, s.toast, TOAST);
    let toast = if s.msg.is_empty() || age >= 1.0 { String::new() } else { format!(" {} {} ", if s.err { "✖" } else { "✔" }, s.msg) };
    let width = (toast.width() as u16).min(area.width / 2);
    let [left, right] = Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(area);
    let mut hints: Vec<Span> = vec![];
    if let Some(v) = &s.update {
        hints.extend([Span::styled(format!(" ⬆ {v} "), bold(GREEN)), Span::styled("is out: , then U ", fg(DIM))]);
    }
    let mut room = (left.width as usize).saturating_sub(hints.iter().map(Span::width).sum());
    let mut keys = FOOT.to_vec();
    keys.sort_by_key(|k| k.2);
    let fits = keys.iter().take_while(|(k, d, _)| {
        let w = k.width() + d.width() + 3;
        let ok = w <= room;
        room = room.saturating_sub(w);
        ok
    });
    let last = fits.count() as u8; // the ranks count up from 0
    let mut x = left.x + hints.iter().map(Span::width).sum::<usize>() as u16;
    for (k, d, _) in FOOT.iter().filter(|k| k.2 < last) {
        // two keys share a word: the first is its left half, the word goes with the more usual one
        let (first, second) = match *k {
            "< >" => ("<", ">"),
            "p -" => ("p", "-"),
            "enter" => ("return", "return"),
            k => (k, k),
        };
        let (key, word) = (k.width() as u16, d.width() as u16);
        hits.push((Rect { x, width: key + word + 3, ..left }, Hit::Key(if first == "p" { first } else { second })));
        if first != second {
            hits.push((Rect { x, width: 2, ..left }, Hit::Key(first)));
            hits.push((Rect { x: x + 3, width: 1, ..left }, Hit::Key(second)));
        }
        x += key + word + 3;
        hints.extend([Span::styled(format!(" {k}"), bold(PINK)), Span::styled(format!(" {d} "), fg(DIM))]);
    }
    f.render_widget(Paragraph::new(Line::from(hints)), left);
    if !toast.is_empty() {
        // slides in from the right edge, then fades out over its last second
        let shown = (progress(t, s.toast, Duration::from_millis(200)) * toast.chars().count() as f64).ceil() as usize;
        let tone = mix(if s.err { RED } else { GREEN }, SUBTLE, (age - 0.75) * 4.0);
        let text: String = toast.chars().take(shown).collect();
        f.render_widget(Paragraph::new(Span::styled(clip(&text, width as usize), bold(tone))).right_aligned(), right);
    }
}

fn overlay(f: &mut Frame, area: Rect, title: &str, hint: &str, color: Rgb) -> (Rect, Block<'static>) {
    f.render_widget(Clear, area);
    let block = boxed(bold(color))
        .title_top(Span::styled(format!(" {title} "), bold(color)))
        .title_bottom(Line::from(Span::styled(format!(" {hint} "), fg(DIM))).right_aligned())
        .padding(Padding::new(2, 2, 1, 0));
    (area, block)
}

/// The prompt's text as lines, with a block cursor on the character it sits before (a space at the end), and
/// how many of the lines lead up to the cursor, so a long value can scroll to keep it in view. The cursor covers a
/// whole grapheme cluster, so an accent or an emoji sequence is never drawn split in two (TB-10).
fn prompt_lines(p: &Prompt, color: Rgb, blink: bool) -> (Vec<Line<'static>>, Vec<Line<'static>>) {
    let chars: Vec<&str> = p.value.graphemes(true).collect();
    let at = p.cursor.min(chars.len());
    let mut lines: Vec<Vec<Span<'static>>> = vec![vec![Span::styled("❯ ", bold(color))]];
    let push = |lines: &mut Vec<Vec<Span<'static>>>, text: String, style: Style| {
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                lines.push(vec![Span::raw("  ")]);
            }
            if !part.is_empty() {
                lines.last_mut().unwrap().push(Span::styled(part.to_string(), style));
            }
        }
    };
    push(&mut lines, chars[..at].concat(), fg(TEXT));
    let (under, rest) = match chars.get(at) {
        Some(&ch) if ch != "\n" => (ch.to_string(), at + 1),
        _ => (" ".to_string(), at),
    };
    let cursor = if !blink {
        fg(TEXT)
    } else if no_color() {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new().fg(c(BASE)).bg(c(color))
    };
    lines.last_mut().unwrap().push(Span::styled(under, cursor));
    let upto: Vec<Line> = lines.iter().cloned().map(Line::from).collect();
    push(&mut lines, chars[rest..].concat(), fg(TEXT));
    (lines.into_iter().map(Line::from).collect(), upto)
}

/// What a new task's text means so far: where it goes, and each short form understood, or not.
fn understood(text: &str, status: &str, projects: &[String], filter: Option<&str>, now: i64) -> Vec<Line<'static>> {
    let q = pick::quick(text, projects, now);
    let project = q.project.as_deref().or(filter).filter(|p| *p != pick::NONE);
    let mut parts =
        vec![Span::styled(format!("→ {status}"), fg(DIM)), project.map_or(Span::styled("no project", fg(DIM)), |p| Span::styled(format!("@{p}"), bold(TEAL)))];
    parts.extend(q.priority.map(|p| Span::styled(p, bold(PEACH))));
    parts.extend(q.due.map(|d| Span::styled(format!("due {}", fmt_when(d.1)), bold(YELLOW))));
    parts.extend(q.tags.iter().map(|t| Span::styled(format!("#{t}"), bold(BLUE))));
    let mut line = vec![];
    for p in parts {
        if !line.is_empty() {
            line.push(Span::styled(" · ", fg(DIM)));
        }
        line.push(p);
    }
    let mut out = vec![Line::from(line)];
    out.extend(q.notes.into_iter().map(|n| Line::styled(format!("{n}, so it stays in the title"), fg(YELLOW))));
    out
}

/// The rows a prompt offers, as many as fit in `room`, with the picked one in view.
fn offered(p: &Prompt, now: i64, w: usize, room: usize) -> Vec<Line<'static>> {
    let rows = p.rows(now);
    let at = p.row.min(rows.len().saturating_sub(1));
    let top = (at + 1).saturating_sub(room);
    let many = p.offer.as_ref().is_some_and(Offer::many);
    let widest = |of: fn(&Pick) -> &str| rows.iter().map(|r| of(r).width()).max().unwrap_or(0);
    // notes give way to long names, down to a third of the row
    let name = widest(|r| &r.label).min(w.saturating_sub(widest(|r| &r.note).min(w / 3) + 6));
    let line = |(i, r): (usize, &Pick)| {
        let mark = match (many, r.on) {
            (false, _) => "",
            (_, true) => "☑ ",
            _ => "☐ ",
        };
        let label = clip(&board::printable(&r.label, false), name);
        let label = format!("{mark}{label}{}", " ".repeat(name.saturating_sub(label.width())));
        let note = clip(&board::printable(&r.note, false), w.saturating_sub(name + mark.width() + 4));
        let style = if i == at { bold(PINK) } else { fg(TEXT) };
        Line::from(vec![Span::styled(if i == at { "▶ " } else { "  " }, bold(PINK)), Span::styled(label, style), Span::styled(format!("  {note}"), fg(DIM))])
    };
    let mut out: Vec<Line> = rows.iter().enumerate().skip(top).take(room).map(line).collect();
    if rows.len() > top + room {
        out.push(Line::styled(format!("  ↓ {} more", rows.len() - top - room), fg(DIM)));
    }
    out
}

fn prompt(f: &mut Frame, area: Rect, p: &Prompt, filter: Option<&str>, v: &View, hits: &mut Vec<(Rect, Hit)>) {
    let ease = 1.0 - (1.0 - progress(v.t, p.opened, POP)).powi(3); // pops open from 60% width
    let w = (72.0 * (0.6 + 0.4 * ease)) as u16;
    let (color, hint) = match (&p.action, &p.offer) {
        _ if p.confirm => (RED, "y delete · n or esc keeps it"),
        (Action::Search, _) => (PINK, "tab project · enter keeps it · esc clears"),
        (Action::Add(_), _) => (PINK, "tab project · enter add · esc cancel"),
        (Action::Description(_), _) => (PINK, "enter save · esc cancel · paste keeps line breaks"),
        (_, Some(o)) if o.many() => (PINK, "type to find or add · space on or off · enter save · esc cancel"),
        (_, Some(_)) => (PINK, "↑ ↓ or type · enter picks · esc cancel"),
        _ => (PINK, "enter save · esc cancel · ctrl-u clears"),
    };
    if p.confirm {
        let (r, block) = overlay(f, centered(area, w, 6), &p.label, hint, color);
        let lines = vec![Line::styled("It leaves the board; huddle update <id> --restore brings it back.", fg(TEXT))];
        return f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), r);
    }
    let blink = (v.t.saturating_duration_since(p.opened).as_millis() / 530).is_multiple_of(2);
    let (lines, upto) = prompt_lines(p, color, blink);
    let inner_w = w.min(area.width).saturating_sub(6);
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let rows = text.line_count(inner_w);
    // under the text: what it means so far, then what there is to pick
    let mut under = match (&p.action, &p.offer) {
        (Action::Add(status), Some(Offer::Words { projects, .. })) => understood(&p.value, status, projects, filter, v.now),
        _ => vec![],
    };
    let room = area.height.saturating_sub(12).clamp(1, 8) as usize;
    let list = offered(p, v.now, inner_w as usize, room);
    let count = p.rows(v.now).len();
    let top_row = (p.row.min(count.saturating_sub(1)) + 1).saturating_sub(room);
    if list.is_empty() && p.offer.as_ref().is_some_and(|o| matches!(o, Offer::Words { .. })) {
        under.push(Line::styled("@project  #tag  !high  due:fri", fg(DIM)));
    }
    if !list.is_empty() {
        under.truncate(1); // a name half typed isn't wrong yet
    }
    let above = under.len() + 1; // and the empty line that goes in first
    under.extend(list);
    if !under.is_empty() {
        under.insert(0, Line::raw(""));
    }
    let h = (rows as u16 + under.len() as u16 + if under.is_empty() { 5 } else { 3 }).max(6).min(area.height);
    let (r, block) = overlay(f, centered(area, w, h), &p.label, hint, color);
    let inner = block.inner(r);
    f.render_widget(block, r);
    // the text always keeps a row, however little room there is
    let [top, below] = Layout::vertical([Constraint::Min(1), Constraint::Length((under.len() as u16).min(inner.height.saturating_sub(1)))]).areas(inner);
    // keep the cursor's row in view when the text is taller than the box
    let at = Paragraph::new(upto).wrap(Wrap { trim: false }).line_count(inner_w).max(1) - 1;
    let skip = (at + 1).saturating_sub(top.height.max(1) as usize);
    f.render_widget(text.scroll((skip as u16, 0)), top);
    f.render_widget(Paragraph::new(under), below);
    for i in top_row..count.min(top_row + room) {
        let y = below.y + (above + i - top_row) as u16;
        if y < below.bottom() {
            hits.push((Rect { y, height: 1, ..below }, Hit::Offer(i)));
        }
    }
}

fn help(f: &mut Frame, area: Rect, errors: &[(i64, String)], focus: Duration, sc: &mut Scroll) {
    // the focus length is the one in the config file (TB-12)
    let focus = format!("focus: {} on it, or stop", plural((focus.as_secs() / 60) as i64, "minute"));
    let keys = [
        ("← → ↑ ↓   h j k l", "pick a task"),
        ("enter", "open the task: everything about it"),
        ("<  >", "move it back or forward"),
        ("d", "mark it done"),
        ("b", "block it, or unblock it"),
        ("a", "add a task here: tab picks its project"),
        ("e  E", "edit the title, or the description"),
        ("o", "set the project"),
        ("n  g", "set story points, or tags"),
        ("t", "set the due date"),
        ("p +   -", "raise or lower the priority"),
        ("x", "delete it"),
        ("u", "undo the last change"),
        ("f", focus.as_str()),
        ("/", "search: words, @project #tag !high due:fri"),
        ("P", "pick the project the board shows"),
        ("tab", "switch between columns and a list"),
        ("esc", "clear search and project filter"),
        ("s", "stand-up for today"),
        ("r", "report: this week in numbers"),
        ("S", "sprint: progress and burndown"),
        (",", "settings: GitHub, updates, theme, focus and the rest"),
        (":", "find any command by name"),
        ("?", "this help"),
        ("q   ctrl-c", "quit"),
        ("", ""),
        ("on a screen", ""),
        ("j k  ↑ ↓", "scroll a line"),
        ("PgUp PgDn", "scroll a page"),
        ("g G  Home End", "go to the top or the end"),
        ("q  esc", "close it"),
        ("e  E", "on a task page: edit any field, the description"),
        ("c  1-9  f", "its criteria, tick one, focus"),
        ("", ""),
        ("in a prompt", ""),
        ("↑ ↓", "pick from the list; typing filters it"),
        ("tab", "finish a word, or pick a project"),
        ("← →  Home End", "move the cursor"),
        ("ctrl-w  ctrl-u", "delete a word, or everything"),
        ("", ""),
        ("mouse", "click a task, a key below, a setting or a choice"),
    ];
    // errors first, newest on top: the toast fades in seconds, this keeps them (T-10)
    let mut lines: Vec<Line> = vec![];
    if !errors.is_empty() {
        lines.push(Line::styled(format!("recent errors ({})", errors.len()), bold(RED)));
        lines.extend(errors.iter().rev().map(|(at, e)| Line::from(vec![Span::styled(format!("{}  ", fmt_when(*at)), fg(DIM)), Span::styled(e.clone(), fg(TEXT))])));
        lines.push(Line::raw(""));
    }
    lines.extend(keys.iter().map(|(k, d)| {
        let style = if d.is_empty() { bold(MAUVE) } else { bold(PINK) };
        Line::from(vec![Span::styled(format!("{k:>17}"), style), Span::styled(format!("   {d}"), fg(TEXT))])
    }));
    let (r, block) = overlay(f, centered(area, 60, lines.len() as u16 + 3), "keys", "j k scroll · q closes", MAUVE);
    scrolling(f, r, block, lines, sc);
}

/// Cuts the middle out of a long path, so both its start and its file name show.
fn clip_middle(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.into();
    }
    let head = clip(s, w / 3);
    let mut tail = String::new();
    for g in s.graphemes(true).rev() {
        if head.width() + tail.width() + g.width() > w {
            break;
        }
        tail.insert_str(0, g);
    }
    head + &tail
}

/// The one of several switches or lines the arrows are on, shown without relying on colour.
fn cursor_style(on: bool, style: Style) -> Style {
    if on { style.add_modifier(Modifier::REVERSED) } else { style }
}

/// A setting's value as its editor: every choice with the current one marked, a switch per day, a stepper with its range.
fn setting_value(spec: &Spec, picked: bool, at: usize, room: usize) -> Vec<Span<'static>> {
    let v = setting_text(spec.key);
    let strong = |on: bool| if on { bold(if picked { YELLOW } else { BLUE }) } else { fg(DIM) };
    let choice = |all: &[(&str, bool)]| -> Vec<Span<'static>> {
        let gap = |i| if i > 0 { "  " } else { "" };
        all.iter().enumerate().map(|(i, (x, on))| Span::styled(format!("{}{} {x}", gap(i), if *on { "●" } else { "○" }), strong(*on))).collect()
    };
    let arrows = |text: String, range: String| {
        let side = |a: &str| Span::styled(if picked { a.to_string() } else { String::new() }, fg(PINK));
        vec![side("‹ "), Span::styled(text, strong(true)), side(" ›"), Span::styled(if picked { format!("   {range}") } else { String::new() }, fg(DIM))]
    };
    match spec.kind {
        Kind::Switch => choice(&[("on", v == "true"), ("off", v != "true")]),
        Kind::Choice(all) => choice(&all.iter().map(|x| (*x, *x == v)).collect::<Vec<_>>()),
        Kind::Number { min, max, unit, .. } => arrows(format!("{v} {unit}"), format!("{min} to {max}")),
        Kind::Time => arrows(v, "00:00 to 23:59".into()),
        Kind::Many(all) => {
            let on = setting_items(spec.key);
            let mark = |x: &str| if on.iter().any(|o| o == x) { "☑" } else { "☐" };
            let one = |(i, x): (usize, &&str)| [Span::styled(format!("{}{x}", mark(x)), cursor_style(picked && i == at, strong(mark(x) == "☑"))), Span::raw(" ")];
            all.iter().enumerate().flat_map(one).collect()
        }
        Kind::List => {
            let items = setting_items(spec.key);
            let text = if items.is_empty() { "none".into() } else { format!("{}: {}", items.len(), items.join("; ")) };
            vec![Span::styled(clip(&text, room), strong(!items.is_empty()))]
        }
        Kind::Sections => {
            let shown: Vec<String> = section_rows().into_iter().filter(|r| r.2).map(|r| r.1).collect();
            vec![Span::styled(clip(&shown.join(" · "), room), strong(true))]
        }
        Kind::Text if v.is_empty() => vec![Span::styled("none", fg(DIM))],
        Kind::Text => vec![Span::styled(clip(&v, room), strong(true))],
        Kind::Path => vec![Span::styled(clip_middle(&v, room), strong(true))],
    }
}

/// The settings screen: the version, the settings in their groups with an editor each, and under them what the picked
/// one is for, its full value when that was cut, and the keys that change it.
fn settings(f: &mut Frame, area: Rect, at: Settings, update: Option<&str>, preview: Option<&(Value, Value)>, sc: &mut Scroll, hits: Option<&mut Vec<(Rect, Hit)>>) {
    const NAME: usize = 22;
    let conf = crate::config::get();
    let version = Span::styled(format!("huddle {}  ", crate::update::CURRENT), fg(TEXT));
    let news = match update {
        Some(v) => Span::styled(format!("⬆ {v} is out: press U to install it"), bold(GREEN)),
        None => Span::styled("c checks GitHub for a newer release", fg(DIM)),
    };
    let w = 78.min(area.width);
    let room = (w as usize).saturating_sub(6 + 3 + NAME);
    let mut lines: Vec<Line> = vec![];
    let mut here = 0; // the line to keep in view
    // what can be clicked: its line, where on it, how wide
    let mut spots: Vec<(usize, usize, usize, Hit)> = vec![];
    for (i, spec) in SPECS.iter().enumerate() {
        if i == 0 || SPECS[i - 1].group != spec.group {
            if i > 0 {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(spec.group, bold(MAUVE)));
        }
        let picked = i == at.row;
        if picked {
            here = lines.len();
        }
        let mut row =
            vec![Span::styled(if picked { " ▶ " } else { "   " }, bold(PINK)), Span::styled(format!("{:<NAME$}", spec.name), if picked { bold(PINK) } else { fg(TEXT) })];
        let value = setting_value(spec, picked, at.at, room);
        spots.push((lines.len(), 0, w as usize, Hit::Setting(i)));
        let mut x = 3 + NAME;
        for (j, sp) in value.iter().enumerate() {
            let part = match spec.kind {
                Kind::Switch | Kind::Choice(_) => Some(j),
                Kind::Many(_) if j % 2 == 0 => Some(j / 2), // a space after each
                Kind::Number { .. } | Kind::Time if picked && (j == 0 || j == 2) => Some(j),
                _ => None,
            };
            spots.extend(part.map(|p| (lines.len(), x, sp.width(), Hit::Part(i, p))));
            x += sp.width();
        }
        let used: usize = value.iter().map(Span::width).sum();
        row.extend(value);
        if !conf.set.contains(&spec.key) && used + 9 <= room {
            row.push(Span::styled("  default", fg(DIM)));
        }
        lines.push(Line::from(row));
        if let Some(n) = at.item.filter(|_| picked) {
            let items: Vec<String> = match spec.kind {
                Kind::Sections => section_rows().into_iter().map(|(p, h, on)| format!("{} {p:<10} {h}", if on { "☑" } else { "☐" })).collect(),
                _ => setting_items(spec.key).iter().enumerate().map(|(j, x)| format!("{}. {x}", j + 1)).collect(),
            };
            here += n + 1;
            for (j, x) in items.iter().enumerate() {
                let text = clip(x, (w as usize).saturating_sub(12));
                spots.push((lines.len(), 0, w as usize, Hit::Item(j)));
                lines.push(Line::from(vec![Span::raw("     "), Span::styled(text, cursor_style(j == n, fg(TEXT)))]));
            }
            if items.is_empty() {
                lines.push(Line::styled("     nothing yet: a adds the first", fg(DIM)));
            }
        }
    }
    let spec = &SPECS[at.row];
    let hint = match spec.kind {
        Kind::List if at.item.is_some() => "a add · e edit · x remove · J K move · esc back",
        Kind::Sections if at.item.is_some() => "space show or hide · e heading · J K move · esc back",
        Kind::Switch | Kind::Choice(_) => "← → change · r default · q closes",
        Kind::Number { .. } | Kind::Time => "← → change · shift: more · enter types it · r default · q closes",
        Kind::Many(_) => "← → pick · space flips · or its number · r default · q closes",
        Kind::List | Kind::Sections => "enter opens it · r default · q closes",
        Kind::Text | Kind::Path => "enter types it · r default · q closes",
    };
    let mut about = vec![Line::styled(spec.about, fg(TEXT))];
    if spec.kind == Kind::Path {
        about.push(Line::styled(setting_text(spec.key), fg(DIM)));
    }
    // the stand-up as these settings make it, in up to half of the screen
    if let Some(p) = preview.filter(|_| spec.group == "Stand-up") {
        about.extend([Line::raw(""), Line::styled("Your stand-up now:", bold(MAUVE))]);
        let room = (area.height / 2).saturating_sub(5) as usize;
        let text = standup_text(p);
        let cut = text.len().saturating_sub(room);
        about.extend(
            text.into_iter()
                .take(room)
                .map(|l| Line::from(l.spans.iter().map(|s| Span::styled(clip(&s.content, w.saturating_sub(6) as usize), l.style)).collect::<Vec<_>>())),
        );
        if cut > 0 {
            about.push(Line::styled(format!("↓ {cut} more"), fg(DIM)));
        }
    }
    let foot_h = Paragraph::new(about.clone()).wrap(Wrap { trim: true }).line_count(w.saturating_sub(6)) as u16;
    let (r, block) = overlay(f, centered(area, w, lines.len() as u16 + foot_h + 7), "settings", hint, MAUVE);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let [head, _, list, _, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(1), Constraint::Fill(1), Constraint::Length(1), Constraint::Length(foot_h)]).areas(inner);
    let file = clip_middle(&conf.file.to_string_lossy(), head.width as usize);
    f.render_widget(Paragraph::new(vec![Line::from(vec![version, news]), Line::styled(file, fg(DIM))]), head);
    let h = list.height as usize;
    sc.top = sc.top.min(here.saturating_sub(1)).max((here + 1).saturating_sub(h)).min(lines.len().saturating_sub(h));
    f.render_widget(Paragraph::new(lines).scroll((sc.top as u16, 0)), list);
    if let Some(hits) = hits {
        for (line, x, width, hit) in spots.into_iter().filter(|s| (sc.top..sc.top + h).contains(&s.0)) {
            hits.push((Rect { x: list.x + x as u16, y: list.y + (line - sc.top) as u16, width: width as u16, height: 1 }.intersection(list), hit));
        }
    }
    f.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), foot);
}

/// A stand-up's lines as they will be pasted, with the headings picked out in colour.
fn standup_text((y, t): &(Value, Value)) -> Vec<Line<'static>> {
    board::standup_lines(y, t).into_iter().map(|(head, l)| Line::styled(l, if head { bold(BLUE) } else { fg(TEXT) })).collect()
}

/// The stand-up, exactly as y copies it; what isn't part of it (warnings, the last report) follows under a line.
fn standup(f: &mut Frame, area: Rect, sd: &(Value, Value), sc: &mut Scroll) {
    let mut lines = standup_text(sd);
    let t = &sd.1;
    // both halves come from one read of the commits, so their warnings are the same
    let warnings: Vec<&str> = t["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let report = t["last_report"]["text"].as_str();
    let w = 76.min(area.width);
    if !warnings.is_empty() || report.is_some() {
        lines.extend([Line::raw(""), Line::styled("─".repeat(w.saturating_sub(6) as usize), fg(SUBTLE)), Line::styled("not copied", fg(DIM))]);
    }
    lines.extend(warnings.iter().map(|w| Line::styled(format!("! {w}"), fg(YELLOW))));
    if let Some(r) = report {
        lines.push(Line::styled("Last report", bold(MAUVE)));
        lines.extend(r.lines().map(|l| Line::styled(l.to_string(), fg(DIM))));
    }
    let rows = Paragraph::new(lines.clone()).wrap(Wrap { trim: false }).line_count(w.saturating_sub(6));
    let title = format!("stand-up · since {}", sd.0["window"]["label"].as_str().unwrap_or("yesterday"));
    let (r, block) = overlay(f, centered(area, w, rows as u16 + 3), &title, "y copy · , format · j k scroll · q closes", BLUE);
    scrolling(f, r, block, lines, sc);
}

fn plural(n: i64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn hours_text(h: Option<f64>) -> String {
    match h {
        None => "–".into(),
        Some(h) if h >= 24.0 => format!("{:.1} d", h / 24.0),
        Some(h) => format!("{h:.1} h"),
    }
}

fn tile(f: &mut Frame, area: Rect, label: &str, value: String, sub: String, color: Rgb) {
    let block = boxed(fg(color));
    let lines = vec![Line::styled(label.to_string(), fg(DIM)), Line::styled(value, bold(color)), Line::styled(sub, fg(DIM))];
    f.render_widget(Paragraph::new(lines).centered().block(block), area);
}

/// Two lists side by side that scroll together with the screen's offset; each says what it cuts.
fn list_pair(f: &mut Frame, area: Rect, left: (Block<'static>, Vec<Line<'static>>), right: (Block<'static>, Vec<Line<'static>>), sc: &mut Scroll) {
    let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(area);
    let (mut sa, mut sb) = (*sc, *sc);
    scrolling(f, a, left.0, left.1, &mut sa);
    scrolling(f, b, right.0, right.1, &mut sb);
    // the longer list sets how far the screen can scroll
    *sc = Scroll { top: sa.top.max(sb.top), height: sa.height };
}

/// The week in numbers: tiles that count up, the charts, what's sitting still and what carries over.
fn report(f: &mut Frame, area: Rect, b: &Board, r: &Value, at: Instant, v: &View, sc: &mut Scroll) {
    let grow = 1.0 - (1.0 - progress(v.t, at, REPORT)).powi(3);
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let up = |v: &Value| ((n(v) as f64) * grow).round() as i64;
    let t = &r["totals"];
    let label = format!("report · this week · {}", r["window"]["label"].as_str().unwrap_or(""));
    let (r_area, block) = overlay(f, area, &label, "j k scroll the lists · q closes", MAUVE);
    let inner = block.inner(r_area);
    f.render_widget(block, r_area);
    // on a short screen the charts give their room to the lists
    let charts = if inner.height >= 26 { Constraint::Fill(1) } else { Constraint::Length(0) };
    let [tiles, mid, low] = Layout::vertical([Constraint::Length(5), charts, Constraint::Fill(1)]).areas(inner);

    let cells = Layout::horizontal([Constraint::Ratio(1, 5); 5]).spacing(1).split(tiles);
    let cycle = &r["cycle_time_hours"];
    let blocked = &r["blocked_hours"];
    tile(f, cells[0], "done", up(&t["done"]).to_string(), format!("{} added", n(&t["added"])), GREEN);
    tile(f, cells[1], "streak", format!("{} days", up(&r["streak_days"])), "workdays in a row".into(), PEACH);
    tile(f, cells[2], "cycle time", hours_text(cycle["median"].as_f64()), format!("median of {}", plural(n(&cycle["tasks"]), "task")), BLUE);
    tile(f, cells[3], "blocked", hours_text(blocked["total"].as_f64().filter(|h| *h > 0.0)), plural(n(&blocked["tasks"]), "task"), RED);
    tile(f, cells[4], "open", up(&t["open"]).to_string(), format!("{} doing · {} overdue", n(&t["doing"]), n(&t["overdue"])), YELLOW);

    if mid.height > 0 {
        let [chart, projects] = Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(mid);
        chart_panel(f, chart, grow, b, v.now);
        project_panel(f, projects, b);
    }

    let status_color = |s: &str| COLUMN[STATUSES.iter().position(|x| *x == s).unwrap_or(0)];
    let still_lines: Vec<Line> = r["sitting_still"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let days = x["days"].as_f64().unwrap_or(0.0);
            let age = if days >= 5.0 {
                RED
            } else if days >= 2.0 {
                PEACH
            } else {
                DIM
            };
            let status = x["status"].as_str().unwrap_or("");
            Line::from(vec![
                Span::styled(format!("{days:>5.1} d  "), bold(age)),
                Span::styled(format!("{status:<8}"), fg(status_color(status))),
                Span::styled(format!("{} {}", x["id"].as_str().unwrap_or(""), x["title"].as_str().unwrap_or("")), fg(TEXT)),
            ])
        })
        .collect();
    let carry_lines: Vec<Line> = r["carry_over"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let status = x["status"].as_str().unwrap_or("");
            let due = x["due"].as_str().map(|d| format!("  ◷ {d}")).unwrap_or_default();
            Line::from(vec![
                Span::styled("▶ ", fg(status_color(status))),
                Span::styled(format!("{} {}", x["id"].as_str().unwrap_or(""), x["title"].as_str().unwrap_or("")), fg(TEXT)),
                Span::styled(due, fg(DIM)),
            ])
        })
        .collect();
    let empty = |lines: Vec<Line<'static>>, text: &'static str| if lines.is_empty() { vec![Line::styled(text, fg(DIM))] } else { lines };
    list_pair(
        f,
        low,
        (panel(" sitting still ".into(), PEACH).padding(Padding::horizontal(1)), empty(still_lines, "nothing in doing, review or blocked")),
        (panel(" carries over ".into(), BLUE).padding(Padding::horizontal(1)), empty(carry_lines, "nothing carries over")),
        sc,
    );
}

/// The running sprint: goal, progress, a burndown that draws itself in, and what's still open.
fn sprint_screen(f: &mut Frame, area: Rect, sp: &Value, at: Instant, t: Instant, sc: &mut Scroll) {
    let grow = 1.0 - (1.0 - progress(t, at, REPORT)).powi(3);
    let str_ = |v: &Value| v.as_str().unwrap_or("").to_string();
    let n = |v: &Value| v.as_f64().unwrap_or(0.0);
    let title = format!("sprint {} · {} · {} – {}", str_(&sp["id"]), str_(&sp["name"]), str_(&sp["starts"]), str_(&sp["ends"]));
    let (r, block) = overlay(f, area, &title, "j k scroll · q closes", MAUVE);
    let inner = block.inner(r);
    f.render_widget(block, r);
    // the burndown shares the room with the open list, and gives it up on a short screen
    let chart_h = if inner.height >= 22 { Constraint::Fill(1) } else { Constraint::Length(0) };
    let [top, gauge, chart, open] = Layout::vertical([Constraint::Length(2), Constraint::Length(1), chart_h, Constraint::Fill(1)]).spacing(1).areas(inner);

    let goal = str_(&sp["goal"]);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![Span::styled("goal  ", fg(DIM)), Span::styled(if goal.is_empty() { "—".into() } else { goal }, bold(TEXT))]),
            Line::from(vec![
                Span::styled(format!("{} days left", sp["days_left"]), fg(YELLOW)),
                Span::styled(format!("   {}/{} tasks done", sp["tasks"]["done"], sp["tasks"]["total"]), fg(GREEN)),
                Span::styled(format!("   {}", str_(&sp["state"])), fg(DIM)),
            ]),
        ]),
        top,
    );
    let (done, scope) = (n(&sp["done"]), n(&sp["scope"]).max(1.0));
    f.render_widget(
        Gauge::default()
            .ratio((done / scope * grow).clamp(0.0, 1.0))
            .use_unicode(true)
            .label(format!("{} of {} {}", sp["done"], sp["scope"], str_(&sp["unit"])))
            .gauge_style(Style::new().fg(c(MAUVE)).bg(c(SURFACE))),
        gauge,
    );

    if chart.height > 0 {
        let days = sp["burndown"].as_array().cloned().unwrap_or_default();
        let shown = ((days.len() as f64) * grow).ceil() as usize;
        let remaining: Vec<(f64, f64)> = days.iter().take(shown).enumerate().map(|(i, d)| (i as f64 + 1.0, n(&d["remaining"]))).collect();
        let ideal: Vec<(f64, f64)> = std::iter::once((0.0, scope)).chain(days.iter().enumerate().map(|(i, d)| (i as f64 + 1.0, n(&d["ideal"])))).collect();
        let remaining: Vec<(f64, f64)> = std::iter::once((0.0, scope)).chain(remaining).collect();
        let span = (days.len() as f64).max(1.0);
        let label = |d: Option<&Value>| Span::styled(d.map(|d| str_(&d["day"])).unwrap_or_default(), fg(DIM));
        let chart_w = Chart::new(vec![
            Dataset::default().name("ideal").marker(Marker::Braille).graph_type(GraphType::Line).style(fg(DIM)).data(&ideal),
            Dataset::default().name("remaining").marker(Marker::Braille).graph_type(GraphType::Line).style(bold(PINK)).data(&remaining),
        ])
        .block(panel(" burndown ".into(), PINK))
        .x_axis(Axis::default().bounds([0.0, span]).style(fg(SUBTLE)).labels([label(days.first()), label(days.last())]))
        .y_axis(Axis::default().bounds([0.0, scope]).style(fg(SUBTLE)).labels([Span::styled("0", fg(DIM)), Span::styled(format!("{scope}"), fg(DIM))]));
        f.render_widget(chart_w, chart);
    }

    let lines: Vec<Line> = sp["open"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let status = str_(&x["status"]);
            let color = COLUMN[STATUSES.iter().position(|s| *s == status).unwrap_or(0)];
            Line::from(vec![Span::styled(format!("{status:<8} "), fg(color)), Span::styled(format!("{} {}", str_(&x["id"]), str_(&x["title"])), fg(TEXT))])
        })
        .collect();
    let lines = if lines.is_empty() { vec![Line::styled("everything in this sprint is done", fg(GREEN))] } else { lines };
    scrolling(f, open, panel(" still open ".into(), BLUE).padding(Padding::horizontal(1)), lines, sc);
}

/// What one event on a task did, in a few words.
fn happened(kind: &str, p: &Value) -> String {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    fn field(f: &str) -> Option<&str> {
        match f {
            "project_id" => Some("project"),
            "due_at" => Some("due date"),
            "sprint_id" => Some("sprint"),
            "parent_id" => Some("parent"),
            "blocked_reason" => Some("blocker"),
            "recur_day" | "done_at" | "deleted_at" | "status" => None,
            f => Some(f),
        }
    }
    let fields: Vec<&str> = p["fields"].as_array().map(|f| f.iter().filter_map(Value::as_str).filter_map(field).collect()).unwrap_or_default();
    let what = match kind {
        "task.add" => format!("added to {}", s("status")),
        "task.status" => format!("moved {} → {}", s("from"), s("to")),
        "task.delete" => "deleted".into(),
        "task.restore" => "restored".into(),
        "task.update" => format!("changed {}", fields.join(", ")),
        "note.add" => format!("{} added", s("kind")),
        k => k.into(),
    };
    match p["auto"].as_str() {
        Some(why) => format!("{what} ({why})"),
        None => what,
    }
}

fn waits(ids: &[i64]) -> String {
    ids.iter().map(|i| fmt_id(*i)).collect::<Vec<_>>().join(", ")
}

/// Everything about one task on a page of its own: the full description, subtasks, time and history.
fn task_page(f: &mut Frame, area: Rect, pg: &TaskPage, now: i64, sc: &mut Scroll) {
    let t = &pg.task;
    let i = STATUSES.iter().position(|s| *s == t.status).unwrap_or(0);
    let p = t.priority as usize;
    let head = |text: &str| Line::styled(text.to_string(), bold(MAUVE));
    let mut lines = vec![Line::styled(t.title.clone(), bold(TEXT)), Line::from(vec![chip(&t.status, COLUMN[i]), Span::raw(" "), chip(PRIORITY[p], PRIO[p])])];
    let mut meta = vec![];
    if let Some(d) = t.due_at {
        meta.push(Span::styled(format!("◷ due {}   ", fmt_when(d)), fg(if d < start_of_day(now) && t.status != "done" { RED } else { TEXT })));
    }
    if let Some(pr) = &t.project {
        meta.push(Span::styled(format!("@{pr}   "), fg(TEAL)));
    }
    if let Some(sp) = &t.sprint {
        meta.push(Span::styled(format!("◆ {sp}   "), fg(MAUVE)));
    }
    if let Some(pts) = t.points {
        meta.push(Span::styled(format!("{pts} points   "), fg(MAUVE)));
    }
    if let Some(pa) = t.parent_id {
        meta.push(Span::styled(format!("↳ subtask of {}   ", fmt_id(pa)), fg(BLUE)));
    }
    if !t.waiting_on.is_empty() {
        meta.push(Span::styled(format!("⧗ waiting on {}   ", waits(&t.waiting_on)), fg(YELLOW)));
    }
    if let Some(r) = &t.recur {
        meta.push(Span::styled(format!("↻ {r}   "), fg(GREEN)));
    }
    if !t.tags.is_empty() {
        meta.push(Span::styled(t.tags.iter().map(|g| format!("#{g}")).collect::<Vec<_>>().join(" "), fg(PINK)));
    }
    if !meta.is_empty() {
        lines.push(Line::from(meta));
    }
    if let Some(r) = t.blocked_reason.as_ref().filter(|r| !r.is_empty()) {
        lines.push(Line::styled(format!("⊘ blocked: {r}"), fg(RED)));
    }

    lines.extend([Line::raw(""), head("Description")]);
    if t.description.is_empty() {
        lines.push(Line::styled("none yet · E writes one", fg(DIM)));
    }
    lines.extend(t.description.lines().map(|l| Line::styled(l.to_string(), fg(TEXT))));

    if !t.criteria.is_empty() {
        lines.extend([Line::raw(""), head(&format!("Acceptance criteria {}/{}", t.met(), t.criteria.len()))]);
        for (n, (text, met)) in t.criteria.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled(if *met { "✔ " } else { "☐ " }, fg(if *met { GREEN } else { YELLOW })),
                Span::styled(format!("{}. ", n + 1), fg(DIM)),
                Span::styled(text.clone(), fg(if *met { DIM } else { TEXT })),
            ]));
        }
    }

    let done = pg.subtasks.iter().filter(|s| s.status == "done").count();
    lines.extend([Line::raw(""), head(&format!("Subtasks {done}/{}", pg.subtasks.len()))]);
    if pg.subtasks.is_empty() {
        lines.push(Line::styled("none", fg(DIM)));
    }
    for st in &pg.subtasks {
        let si = STATUSES.iter().position(|s| *s == st.status).unwrap_or(0);
        lines.push(Line::from(vec![
            Span::styled(if st.status == "done" { "✔ " } else { "☐ " }, fg(if st.status == "done" { GREEN } else { BLUE })),
            Span::styled(format!("{:<8} ", st.status), fg(COLUMN[si])),
            Span::styled(format!("{} ", fmt_id(st.id)), fg(DIM)),
            Span::styled(st.title.clone(), fg(TEXT)),
        ]));
    }

    lines.extend([Line::raw(""), head("Time")]);
    let running = if pg.timing { " · timer running" } else { "" };
    lines.push(if t.spent > 0 || pg.timing {
        Line::styled(format!("⧗ {} tracked{running}", fmt_minutes(t.spent)), fg(PEACH))
    } else {
        Line::styled("nothing tracked yet · f starts a focus session", fg(DIM))
    });

    lines.extend([Line::raw(""), head(&format!("Notes {}", pg.notes.len()))]);
    if pg.notes.is_empty() {
        lines.push(Line::styled("none", fg(DIM)));
    }
    for n in &pg.notes {
        let kind = if n.kind == "note" { String::new() } else { format!("{} · ", n.kind) };
        for (i, l) in n.content.lines().enumerate() {
            let when = if i == 0 { format!("{:<20} ", fmt_when(n.at)) } else { " ".repeat(21) };
            let kind = if i == 0 { kind.clone() } else { String::new() };
            lines.push(Line::from(vec![Span::styled(when, fg(DIM)), Span::styled(kind, fg(MAUVE)), Span::styled(l.to_string(), fg(TEXT))]));
        }
    }

    lines.extend([Line::raw(""), head("History")]);
    for (at, kind, payload) in &pg.history {
        lines.push(Line::from(vec![Span::styled(format!("{:<20} ", fmt_when(*at)), fg(DIM)), Span::styled(happened(kind, payload), fg(TEXT))]));
    }
    if pg.history.is_empty() {
        lines.push(Line::styled("nothing recorded", fg(DIM)));
    }

    let (r, block) = overlay(
        f,
        area,
        &format!("{} · {}", fmt_id(t.id), clip(&t.title, 50)),
        if t.criteria.is_empty() {
            "e edit · c criteria · f focus · j k scroll · esc closes"
        } else {
            "e edit · c criteria · 1-9 check · f focus · j k scroll · esc closes"
        },
        COLUMN[i],
    );
    scrolling(f, r, block, lines, sc);
}

fn intro(f: &mut Frame, area: Rect, age: Duration, now: i64) {
    let secs = age.as_secs_f64();
    let greet = match hour(now) {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        _ => "Good evening",
    };
    let msg = format!("{greet}! Let's see what's on the board.");
    let typed: String = msg.chars().take((secs / 0.022) as usize).collect();
    let typing = typed.len() < msg.len();
    let eyes = if (0.8..0.95).contains(&secs) { "─ ─" } else { "◠ ◠" }; // one blink
    let filled = ((secs / INTRO.as_secs_f64()) * 24.0).min(24.0) as usize;
    let face = ["╭─────╮".to_string(), format!("│ {eyes} │"), "│  ◡  │".into(), "╰─────╯".into()];
    let gap = Span::raw("   ");
    let lines = vec![
        Line::from(
            [
                vec![Span::styled(face[0].clone(), fg(PINK)), gap.clone()],
                gradient("huddle", PINK, BLUE),
                vec![Span::styled(format!("  v{}", env!("CARGO_PKG_VERSION")), fg(DIM))],
            ]
            .concat(),
        ),
        Line::from(vec![Span::styled(face[1].clone(), fg(PINK)), gap.clone(), Span::styled(typed, fg(TEXT)), Span::styled(if typing { "▎" } else { "" }, fg(PINK))]),
        Line::from(
            [
                vec![Span::styled(face[2].clone(), fg(PINK)), gap.clone()],
                gradient(&"▰".repeat(filled), TEAL, MAUVE),
                vec![Span::styled("▱".repeat(24 - filled), fg(SUBTLE))],
            ]
            .concat(),
        ),
        Line::from(vec![Span::styled(face[3].clone(), fg(PINK)), gap, Span::styled(if filled < 24 { "loading your board…" } else { "ready" }, fg(DIM))]),
    ];
    f.render_widget(Paragraph::new(lines), centered(area, 60, 4));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_counts_cells_and_cuts_between_whole_characters() {
        assert_eq!(clip("日本語", 6), "日本語");
        assert_eq!(clip("日本語", 4), "日…"); // two cells each, plus the ellipsis
        assert_eq!(clip("e\u{301}tude", 3), "e\u{301}t…"); // é written as e + accent stays whole
        assert_eq!(clip("👍🏽 ok", 3), "👍🏽…");
        assert_eq!(pad("日本", 6), "日本  ");
    }

    #[test]
    fn the_light_theme_swaps_every_palette_colour_for_latte() {
        let dark = Look { theme: "dark", depth: Depth::True, bare: false };
        let light = Look { theme: "light", depth: Depth::True, bare: false };
        assert_eq!(paint(MAUVE, dark), Color::Rgb(203, 166, 247));
        assert_eq!(paint(MAUVE, light), Color::Rgb(136, 57, 239)); // brand Violet, #8839EF
        assert_eq!(paint(BASE, light), Color::Rgb(239, 241, 245));
        for c in [TEXT, DIM, SUBTLE, SURFACE, PANEL, BASE, RED, PEACH, YELLOW, GREEN, TEAL, BLUE, MAUVE, PINK, OVERLAY] {
            assert!(LATTE.iter().any(|(d, _)| *d == c), "{c:?} has no Latte colour");
        }
        // a Latte colour is never also a Mocha one, so a blend already in Latte isn't swapped twice
        assert!(LATTE.iter().all(|(_, l)| LATTE.iter().all(|(d, _)| d != l)));
    }

    #[test]
    fn fewer_colours_map_to_the_nearest_the_terminal_has() {
        use Color::*;
        assert_eq!(xterm256((0, 0, 0)), 16);
        assert_eq!(xterm256((255, 255, 255)), 231);
        assert_eq!(xterm256((255, 0, 0)), 196);
        assert_eq!(xterm256((128, 128, 128)), 244); // grey ramp: 8 + 10 × 12 = 128
        assert_eq!([BASE, PANEL, SURFACE].map(xterm256), [232, 234, 236]); // three greys, so the steps still show
        assert_eq!(xterm256(BLUE), 111); // (135, 175, 255)
        assert_eq!(paint(RED, Look { theme: "dark", depth: Depth::X256, bare: false }), Indexed(xterm256(RED)));
        let hues = [RED, PEACH, YELLOW, GREEN, TEAL, BLUE, MAUVE, PINK].map(ansi16);
        assert_eq!(hues, [LightRed, LightYellow, LightYellow, LightGreen, LightCyan, LightBlue, LightMagenta, LightMagenta]);
        assert_eq!([TEXT, DIM, SURFACE, BASE].map(ansi16), [White, Gray, DarkGray, Black]);
        let latte = |c| tone(c, "light");
        assert_eq!([RED, GREEN, BLUE, MAUVE].map(|c| ansi16(latte(c))), [Red, Green, Blue, Magenta]);
    }

    #[test]
    fn auto_colours_are_truecolor_only_where_the_terminal_says_so() {
        use std::ffi::OsString;
        let with = |vars: &'static [(&'static str, &'static str)]| move |k: &str| vars.iter().find(|v| v.0 == k).map(|v| OsString::from(v.1));
        assert_eq!(depth("auto", with(&[("COLORTERM", "truecolor")])), Depth::True);
        assert_eq!(depth("auto", with(&[("COLORTERM", "24bit")])), Depth::True);
        assert_eq!(depth("auto", with(&[("WT_SESSION", "abc")])), Depth::True);
        assert_eq!(depth("auto", with(&[("TERM_PROGRAM", "Apple_Terminal")])), Depth::X256);
        assert_eq!(depth("auto", with(&[])), Depth::X256);
        assert_eq!(depth("16", with(&[("COLORTERM", "truecolor")])), Depth::X16); // asked for by name: wins
        assert_eq!(depth("truecolor", with(&[])), Depth::True);
    }

    /// WCAG 2 relative luminance and contrast ratio.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let lin = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: Rgb| 0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2);
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Every colour drawn as text reaches 4.5:1 on the background in both themes, and 3:1 on the selected card or
    /// row (where the bar and bold title also mark it); the body text keeps 4.5:1 there too. The progress fills are
    /// indicators, held to 3:1 on their track. SUBTLE is left out: it only draws borders and empty bar segments,
    /// decoration that a title or a count next to it already says (NFR-A11Y-4).
    #[test]
    fn text_colours_reach_wcag_contrast_in_both_themes() {
        let text = [TEXT, DIM, RED, PEACH, YELLOW, GREEN, TEAL, BLUE, MAUVE, PINK, OVERLAY];
        for theme in ["dark", "light"] {
            let (base, panel, surface) = (tone(BASE, theme), tone(PANEL, theme), tone(SURFACE, theme));
            for c in text {
                let fg = tone(c, theme);
                assert!(contrast(fg, base) >= 4.5, "{theme}: {c:?} as {fg:?} is {:.2}:1 on the base", contrast(fg, base));
                assert!(contrast(fg, panel) >= 4.5, "{theme}: {c:?} as {fg:?} is {:.2}:1 on a panel", contrast(fg, panel));
                assert!(contrast(fg, surface) >= 3.0, "{theme}: {c:?} as {fg:?} is {:.2}:1 on the selection", contrast(fg, surface));
            }
            assert!(contrast(tone(TEXT, theme), surface) >= 4.5, "{theme}: text on the selection");
            for fill in [GREEN, PEACH, MAUVE] {
                assert!(contrast(tone(fill, theme), surface) >= 3.0, "{theme}: gauge fill {fill:?}");
            }
        }
    }

    #[test]
    fn the_light_theme_in_16_colours_keeps_text_readable_and_the_selection_visible() {
        use Color::*;
        let l = Look { theme: "light", depth: Depth::X16, bare: false };
        // xterm's default palette, a stand-in for whatever the terminal's own is
        let xterm = |c: Color| match c {
            Black => (0, 0, 0),
            DarkGray => (127, 127, 127),
            Gray => (229, 229, 229),
            White => (255, 255, 255),
            c => panic!("{c:?} is not a grey"),
        };
        let bg = xterm(paint(BASE, l));
        assert!(contrast(xterm(paint(TEXT, l)), bg) >= 4.5);
        assert!(contrast(xterm(paint(DIM, l)), bg) >= 3.0); // dim text is dark grey, never grey on white
        assert_ne!(paint(DIM, l), Gray);
        assert_ne!(paint(SURFACE, l), paint(BASE, l));
        assert!(reversed(l)); // and the selection is reverse video, which every palette shows
        assert!(!reversed(Look { theme: "dark", depth: Depth::X16, bare: false }) && !reversed(Look { theme: "light", depth: Depth::True, bare: false }));
        // the hues are the dark ANSI ones, which a light terminal draws dark enough to read
        let hues = [RED, PEACH, YELLOW, GREEN, TEAL, BLUE, MAUVE, PINK].map(|c| paint(c, l));
        assert_eq!(hues, [Red, Yellow, Yellow, Green, Cyan, Blue, Magenta, Magenta]);
        // dark in 16 colours is as before
        let dark = Look { theme: "dark", depth: Depth::X16, bare: false };
        assert_eq!([TEXT, DIM, SURFACE, BASE].map(|c| paint(c, dark)), [White, Gray, DarkGray, Black]);
    }
}
