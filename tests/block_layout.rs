//! Geometry tests for the `Block` renderer: borders must never shift, frames must never
//! exceed the viewport and the cursor must agree with the drawn layout.
#![cfg(feature = "widgets")]

use std::sync::Arc;

use rigging::{
    Color,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    render::{Block, ScrollMode, Widget},
    style::{Align, BorderStyle, Margin, Padding},
    utils::ansi::visible_width,
    widgets::Input,
};

/// Minimal custom widget returning fixed lines.
struct Lines(Vec<String>);

impl Widget for Lines {
    type State = ();
    type Output = ();
    type Event = ();

    fn render_frame(
        &mut self,
        _state: &Arc<()>,
        _max_width: Option<usize>,
        _is_final: bool,
    ) -> Vec<String> {
        self.0.clone()
    }

    fn extract_output(&mut self) {}
}

/// Custom widget that uses the optional hints: pinned rows, focus and scroll mode.
struct Hinted {
    lines: Vec<String>,
    pinned: (usize, usize),
    focus: Option<(usize, usize)>,
    mode: ScrollMode,
    cursor: Option<(usize, usize)>,
}

impl Hinted {
    fn numbered(n: usize) -> Self {
        Self {
            lines: (0..n).map(|i| format!("row {i}")).collect(),
            pinned: (0, 0),
            focus: None,
            mode: ScrollMode::Top,
            cursor: None,
        }
    }
}

impl Widget for Hinted {
    type State = ();
    type Output = ();
    type Event = ();

    fn render_frame(&mut self, _s: &Arc<()>, _w: Option<usize>, _f: bool) -> Vec<String> {
        self.lines.clone()
    }

    fn pinned_rows(&self) -> (usize, usize) {
        self.pinned
    }

    fn focus_rows(&self) -> Option<(usize, usize)> {
        self.focus
    }

    fn scroll_mode(&self) -> ScrollMode {
        self.mode
    }

    fn cursor_position(&self) -> Option<(usize, usize)> {
        self.cursor
    }

    fn extract_output(&mut self) {}
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn text(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| strip_ansi_escapes::strip_str(l).trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn block(lines: &[&str]) -> Block<Lines> {
    Block::new(Lines(lines.iter().map(|s| s.to_string()).collect()), ())
}

fn widths(lines: &[String]) -> Vec<usize> {
    lines
        .iter()
        .filter(|l| !l.is_empty())
        .map(|l| visible_width(l))
        .collect()
}

fn assert_rectangular(lines: &[String]) {
    let w = widths(lines);
    assert!(!w.is_empty());
    assert!(
        w.iter().all(|x| *x == w[0]),
        "border is torn, widths: {w:?}\n{lines:#?}"
    );
}

#[test]
fn tabs_do_not_shift_the_right_border() {
    let mut b = block(&["a\tb", "plain", "\tindented"])
        .border_style(BorderStyle::Rounded)
        .padding(Padding::hor(1));
    let lines = b.render_frame_with_viewport(80, None, false);
    assert_rectangular(&lines);
}

#[test]
fn wide_characters_keep_the_frame_rectangular() {
    let mut b = block(&["漢字漢字漢字", "ascii", "emoji 🙂 here"]).border_style(BorderStyle::Single);
    let lines = b.render_frame_with_viewport(80, None, false);
    assert_rectangular(&lines);
}

#[test]
fn styled_text_does_not_break_widths() {
    let mut b = block(&["\x1b[31mred\x1b[0m text", "\x1b[1;4mbold\x1b[0m"])
        .border_style(BorderStyle::Double)
        .background_color(Color::Rgb { r: 10, g: 20, b: 30 });
    let lines = b.render_frame_with_viewport(80, None, false);
    assert_rectangular(&lines);
}

#[test]
fn overlong_lines_are_cut_instead_of_pushing_the_border() {
    let long = "x".repeat(500);
    let mut b = block(&[long.as_str()]).border_style(BorderStyle::Rounded);
    let lines = b.render_frame_with_viewport(40, None, false);

    assert_rectangular(&lines);
    for l in &lines {
        assert!(visible_width(l) <= 39, "frame wider than the terminal: {}", visible_width(l));
    }
}

#[test]
fn overlong_titles_are_trimmed() {
    let mut b = block(&["body"])
        .border_style(BorderStyle::Rounded)
        .title(" a very very long title that cannot fit ", Align::TopLeft)
        .title(" another long title on the right ", Align::TopRight)
        .title(" centered title ", Align::TopCenter);
    let lines = b.render_frame_with_viewport(30, None, false);

    assert_rectangular(&lines);
    for l in &lines {
        assert!(visible_width(l) <= 29);
    }
}

#[test]
fn frame_never_exceeds_viewport_or_max_height() {
    let content: Vec<String> = (0..100).map(|i| format!("row {i}")).collect();
    let refs: Vec<&str> = content.iter().map(String::as_str).collect();

    // viewport is the smaller limit
    let mut b = block(&refs).border_style(BorderStyle::Single).max_height(30);
    let lines = b.render_frame_with_viewport(80, Some(12), false);
    assert_eq!(lines.len(), 12);

    // max_height is the smaller limit
    let mut b = block(&refs).border_style(BorderStyle::Single).max_height(8);
    let lines = b.render_frame_with_viewport(80, Some(50), false);
    assert_eq!(lines.len(), 8);

    // no limits: everything is rendered (final frame)
    let mut b = block(&refs).border_style(BorderStyle::Single);
    let lines = b.render_frame_with_viewport(80, None, true);
    assert_eq!(lines.len(), 102);
}

#[test]
fn margins_and_padding_count_against_the_height_limit() {
    let content: Vec<String> = (0..50).map(|i| format!("row {i}")).collect();
    let refs: Vec<&str> = content.iter().map(String::as_str).collect();

    let mut b = block(&refs)
        .border_style(BorderStyle::Rounded)
        .padding_ver(1)
        .margin(Margin::ver(1));
    let lines = b.render_frame_with_viewport(80, Some(15), false);
    assert_eq!(lines.len(), 15);
    assert_eq!(b.vertical_overhead(), 6);
}

#[test]
fn min_height_pads_the_frame() {
    let mut b = block(&["one line"]).border_style(BorderStyle::Rounded).min_height(8);
    let lines = b.render_frame_with_viewport(80, None, false);
    assert_eq!(lines.len(), 8);
    assert_rectangular(&lines);
}

#[test]
fn fixed_height_is_stable_for_changing_content() {
    let mut a = block(&["x"]).border_style(BorderStyle::Single).height(6);
    let mut b = block(&["x", "y", "z", "w"]).border_style(BorderStyle::Single).height(6);
    assert_eq!(
        a.render_frame_with_viewport(80, None, false).len(),
        b.render_frame_with_viewport(80, None, false).len()
    );
}

#[test]
fn min_height_is_clamped_to_the_viewport() {
    let mut b = block(&["x"]).border_style(BorderStyle::Single).min_height(50);
    let lines = b.render_frame_with_viewport(80, Some(10), false);
    assert_eq!(lines.len(), 10);
}

#[test]
fn block_windows_any_custom_widget_and_draws_the_scrollbar() {
    let mut b = Block::new(Hinted::numbered(40), ());
    let lines = b.render_frame_with_viewport(40, Some(5), false);

    assert_eq!(lines.len(), 5);
    assert!(text(&lines).contains("row 0"));
    assert!(!text(&lines).contains("row 39"));
    assert!(lines.iter().any(|l| l.contains('┃')), "scrollbar expected");
    for l in &lines {
        assert!(visible_width(l) <= 39);
    }
}

#[test]
fn block_scrolls_custom_widgets_with_the_standard_keys() {
    let mut b = Block::new(Hinted::numbered(40), ());
    let top = b.render_frame_with_viewport(40, Some(5), false);

    assert!(b.process_key(press(KeyCode::PageDown)));
    let next = b.render_frame_with_viewport(40, Some(5), false);
    assert_ne!(top, next);

    assert!(b.process_key(press(KeyCode::End)));
    let end = b.render_frame_with_viewport(40, Some(5), false);
    assert!(text(&end).contains("row 39"));
    assert!(!b.process_key(press(KeyCode::Down)), "already at the bottom");

    assert!(b.process_key(press(KeyCode::Home)));
    assert_eq!(b.render_frame_with_viewport(40, Some(5), false), top);

    // vim keys
    assert!(b.process_key(press(KeyCode::Char('j'))));
    assert!(b.process_key(press(KeyCode::Char('G'))));
    assert!(b.process_key(press(KeyCode::Char('g'))));
}

#[test]
fn no_scrolling_when_everything_fits() {
    let mut b = Block::new(Hinted::numbered(3), ());
    let lines = b.render_frame_with_viewport(40, Some(10), false);
    assert_eq!(lines.len(), 3);
    assert!(!text(&lines).contains('┃'));
    assert!(!b.process_key(press(KeyCode::PageDown)));
}

#[test]
fn pinned_rows_stay_while_the_rest_scrolls() {
    let mut w = Hinted::numbered(40);
    w.pinned = (2, 1);
    let mut b = Block::new(w, ());

    let lines = b.render_frame_with_viewport(40, Some(8), false);
    assert_eq!(lines.len(), 8);
    assert!(text(&lines).starts_with("row 0\nrow 1"));
    assert!(text(&lines).trim_end().ends_with("row 39"));

    b.process_key(press(KeyCode::PageDown));
    let lines = b.render_frame_with_viewport(40, Some(8), false);
    let t = text(&lines);
    assert!(t.starts_with("row 0\nrow 1"), "header is pinned");
    assert!(t.trim_end().ends_with("row 39"), "footer is pinned");
    assert!(t.contains("row 7"), "the middle moved");
}

#[test]
fn pinned_areas_are_shrunk_to_leave_room_for_scrolling() {
    let mut w = Hinted::numbered(40);
    w.pinned = (30, 30);
    let mut b = Block::new(w, ());

    for rows in 1..=10 {
        let lines = b.render_frame_with_viewport(40, Some(rows), false);
        assert_eq!(lines.len(), rows);
    }
}

#[test]
fn focused_rows_are_kept_visible() {
    let mut w = Hinted::numbered(100);
    w.focus = Some((60, 61));
    let mut b = Block::new(w, ());

    let lines = b.render_frame_with_viewport(40, Some(6), false);
    assert!(text(&lines).contains("row 60"));

    b.inner.focus = Some((5, 6));
    let lines = b.render_frame_with_viewport(40, Some(6), false);
    assert!(text(&lines).contains("row 5"));

    // a focus inside the pinned header is ignored, the window stays valid
    b.inner.pinned = (2, 0);
    b.inner.focus = Some((0, 1));
    let lines = b.render_frame_with_viewport(40, Some(6), false);
    assert_eq!(lines.len(), 6);
}

#[test]
fn follow_tail_sticks_until_the_user_scrolls_up() {
    let mut w = Hinted::numbered(40);
    w.mode = ScrollMode::FollowTail;
    let mut b = Block::new(w, ());

    let lines = b.render_frame_with_viewport(40, Some(5), false);
    assert!(text(&lines).contains("row 39"));

    b.inner.lines.extend((40..60).map(|i| format!("row {i}")));
    let lines = b.render_frame_with_viewport(40, Some(5), false);
    assert!(text(&lines).contains("row 59"), "keeps following");

    b.process_key(press(KeyCode::PageUp));
    b.inner.lines.extend((60..80).map(|i| format!("row {i}")));
    let lines = b.render_frame_with_viewport(40, Some(5), false);
    assert!(!text(&lines).contains("row 79"), "stays where the user scrolled");

    b.process_key(press(KeyCode::End));
    let lines = b.render_frame_with_viewport(40, Some(5), false);
    assert!(text(&lines).contains("row 79"), "End resumes following");
}

#[test]
fn cursor_row_is_mapped_into_the_window() {
    let mut w = Hinted::numbered(100);
    w.cursor = Some((3, 50));
    let mut b = Block::new(w, ()).show_cursor(true);

    // the cursor row is the default focus: the window moves to it
    let lines = b.render_frame_with_viewport(40, Some(6), false);
    assert_eq!(lines.len(), 6);
    let (x, y) = b.calculate_cursor_offset().expect("cursor is visible");
    assert_eq!(x, 3);
    assert!((y as usize) < 6);
    assert!(text(&lines).lines().nth(y as usize).unwrap().contains("row 50"));

    // the cursor row is the default focus, so the window never leaves it
    b.process_key(press(KeyCode::Home));
    let _ = b.render_frame_with_viewport(40, Some(6), false);
    assert!(b.calculate_cursor_offset().is_some());
}

#[test]
fn esc_cancels_only_cancellable_blocks() {
    // default: widgets keep `cancel_on_esc() == true`
    let mut b = Block::new(Hinted::numbered(3), ());
    assert!(b.process_key(press(KeyCode::Esc)));
    assert!(b.is_cancelled());

    // explicit opt-out
    let mut b = Block::new(Hinted::numbered(3), ()).cancellable(false);
    assert!(!b.process_key(press(KeyCode::Esc)));
    assert!(!b.is_cancelled());
}

#[test]
fn key_releases_and_modified_keys_do_not_scroll() {
    use rigging::crossterm::event::KeyEventKind;

    let mut b = Block::new(Hinted::numbered(40), ());
    let _ = b.render_frame_with_viewport(40, Some(5), false);

    let mut release = press(KeyCode::PageDown);
    release.kind = KeyEventKind::Release;
    assert!(!b.process_key(release));

    // Ctrl+J must stay available to widgets
    assert!(!b.process_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)));
}

#[test]
fn scrollbar_follows_the_scroll_position() {
    let mut b = Block::new(Hinted::numbered(100), ());
    let first = b.render_frame_with_viewport(40, Some(10), false);
    assert!(first[0].contains('┃'), "thumb starts at the top");

    b.process_key(press(KeyCode::End));
    let last = b.render_frame_with_viewport(40, Some(10), false);
    assert!(last[9].contains('┃'), "thumb ends at the bottom");
}

#[test]
fn background_applies_to_every_named_color() {
    for color in [
        Color::Red,
        Color::DarkRed,
        Color::Grey,
        Color::DarkGrey,
        Color::White,
        Color::Cyan,
        Color::AnsiValue(200),
    ] {
        let mut b = block(&["x"]).background_color(color);
        let lines = b.render_frame_with_viewport(20, None, false);
        assert!(lines[0].contains("\x1b[48"), "no background for {color:?}");
    }
}

#[test]
fn resets_inside_text_keep_the_background() {
    let mut b = block(&["\x1b[31mred\x1b[0m after"]).background_color(Color::Blue);
    let lines = b.render_frame_with_viewport(40, None, false);
    let line = &lines[0];

    // after every reset the background escape must follow
    let reset = line.find("\x1b[0m").unwrap();
    assert!(line[reset..].starts_with("\x1b[0m\x1b[48"));
}

#[test]
fn cursor_offset_matches_the_drawn_layout() {
    // titles without a border still reserve a border row and two columns
    let mut b = Input::new()
        .title("t", Align::TopLeft)
        .show_cursor(true);
    let _ = b.render_frame_with_viewport(40, None, false);
    assert_eq!(b.calculate_cursor_offset(), Some((1, 1)));

    // a border with both lines hidden draws no side columns, so the cursor must not move
    let mut b = Input::new()
        .border_style(BorderStyle::Single)
        .no_top_border(true)
        .no_bottom_border(true)
        .show_cursor(true);
    let _ = b.render_frame_with_viewport(40, None, false);
    assert_eq!(b.calculate_cursor_offset(), Some((0, 0)));

    // regular bordered widget with margin and padding
    let mut b = Input::new()
        .border_style(BorderStyle::Rounded)
        .margin(Margin::new(1, 0, 0, 2))
        .padding(Padding::new(1, 0, 0, 3))
        .show_cursor(true);
    let _ = b.render_frame_with_viewport(40, None, false);
    assert_eq!(b.calculate_cursor_offset(), Some((2 + 1 + 3, 1 + 1 + 1)));
}

#[test]
fn overheads_match_the_rendered_frame() {
    let mut b = block(&["abc"])
        .border_style(BorderStyle::Rounded)
        .padding(Padding::new(1, 2, 1, 2))
        .margin(Margin::new(1, 1, 1, 1));
    let lines = b.render_frame_with_viewport(80, None, false);

    assert_eq!(lines.len(), 1 + b.vertical_overhead());
    // margin.left + border(2) + padding(4) + content(3)
    let frame_w = visible_width(&lines[2]);
    assert_eq!(frame_w, 1 + 1 + 2 + 3 + 2 + 1);
    assert_eq!(b.horizontal_overhead(), 1 + 1 + 2 + 2 + 1 + 1);
}

#[test]
fn scrollbar_color_is_applied_to_scrollable_widgets() {
    use rigging::widgets::SelectMenu;

    let items: Vec<String> = (1..=50).map(|i| format!("item {i}")).collect();

    let mut colored = SelectMenu::new("Pick", items.clone()).scrollbar_color(Color::Red);
    let lines = colored.render_frame_with_viewport(40, Some(8), false);
    assert!(lines.iter().any(|l| l.contains("\x1b[38;5;9m┃")));

    // default stays dark grey
    let mut plain = SelectMenu::new("Pick", items);
    let lines = plain.render_frame_with_viewport(40, Some(8), false);
    assert!(lines.iter().any(|l| l.contains("\x1b[38;5;8m┃")));
}
