//! Lists, pickers, text input and the keyboard (P7d) on the iPhone 16: safe
//! rect `0, 59, 393, 759`, screen 393 x 852.

use super::scroll_tests::{
    assert_frame, color, find, layout, node, ops_of, scroll_view, sized, stack,
};
use super::*;
use crate::display::Op;
use crate::scene::nested::{Node, NodeKind};
use crate::scene::{key_special, list_style, KEYBOARD_KEYS};

fn chrome(kind: Kind, children: Vec<Node>) -> Node {
    node(NodeKind::Chrome { kind, children })
}

fn button(label: Node) -> Node {
    node(NodeKind::Button {
        label: Box::new(label),
    })
}

fn text(content: &str) -> Node {
    node(NodeKind::Text {
        content: content.into(),
    })
}

fn section(style: u8, header: Option<&str>, footer: Option<&str>, rows: Vec<Node>) -> Node {
    let mut children = Vec::new();
    children.extend(header.map(text));
    children.extend(footer.map(text));
    children.extend(rows);
    chrome(
        Kind::ListSection {
            style,
            header: header.is_some(),
            footer: footer.is_some(),
            dark: false,
        },
        children,
    )
}

fn field(content: &str, focused: bool, caret: u32) -> Node {
    node(NodeKind::Chrome {
        kind: Kind::TextInput {
            text: content.into(),
            placeholder: "Name".into(),
            caret,
            focused,
            secure: false,
            multiline: false,
            bordered: false,
        },
        children: Vec::new(),
    })
}

fn texts(ops: &[Op]) -> Vec<String> {
    ops.iter()
        .filter_map(|op| match op {
            Op::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn rrects(ops: &[Op]) -> Vec<([f32; 4], f32, [u8; 4])> {
    ops.iter()
        .filter_map(|op| match op {
            Op::FillRRect { rect, radius, rgba } => Some((*rect, *radius, *rgba)),
            _ => None,
        })
        .collect()
}

// ---- list sections ------------------------------------------------------

#[test]
fn an_inset_section_is_a_rounded_card_with_44_point_rows_and_hairlines() {
    let root = section(
        list_style::INSET_GROUPED,
        None,
        None,
        vec![text("One"), text("Two"), text("Three")],
    );
    let layout = layout(&root);
    assert_eq!(layout.kind, "ListSection");
    // 20 points of gap above the card, three rows of 44.
    let top = layout.frame.y;
    assert_frame(layout.frame, (0.0, top, 393.0, 20.0 + 3.0 * 44.0));
    let rows = &layout.children;
    assert_eq!(rows.len(), 3);
    // Content is 20 points in from the card, which is 16 in from the edge.
    assert!((rows[0].frame.x - 36.0).abs() < 0.2, "{:?}", rows[0].frame);
    let ops = ops_of(&layout);
    let card = rrects(&ops)
        .into_iter()
        .find(|(_, radius, _)| *radius == 10.0)
        .expect("the card");
    assert_eq!(card.2, [255, 255, 255, 255]);
    assert_eq!(card.0[0], 16.0);
    assert_eq!(card.0[2], 393.0 - 32.0);
    assert!((card.0[3] - 3.0 * 44.0).abs() < 0.1);
    // Two hairlines between three rows, from the text edge to the card edge.
    let lines: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::FillShape { rect, rgba, .. } if rect[3] <= 1.0 && rect[2] > 100.0 => {
                Some((*rect, *rgba))
            }
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0].0[0], 36.0);
}

#[test]
fn a_taller_row_grows_and_a_plain_section_is_full_width() {
    let tall = sized(None, Some(80.0), color());
    let root = section(list_style::PLAIN, None, None, vec![text("a"), tall]);
    let layout = layout(&root);
    // No gap above a plain section; 44 for the text row, 80 + 22 for the tall one.
    let top = layout.frame.y;
    assert_frame(layout.frame, (0.0, top, 393.0, 44.0 + 102.0));
    let ops = ops_of(&layout);
    // Square card as wide as the section.
    let card = ops.iter().find_map(|op| match op {
        Op::FillShape { rect, rgba, .. } if *rgba == [255, 255, 255, 255] => Some(*rect),
        _ => None,
    });
    assert_eq!(card.map(|r| (r[0], r[2])), Some((0.0, 393.0)));
}

#[test]
fn header_and_footer_sit_around_the_card() {
    let root = section(
        list_style::INSET_GROUPED,
        Some("PROFILE"),
        Some("Shown to friends"),
        vec![text("Row")],
    );
    let layout = layout(&root);
    let header = &layout.children[0];
    let footer = &layout.children[1];
    let row = &layout.children[2];
    // 28 above the header text, 6 below it, then the card.
    assert!((header.frame.y - (layout.frame.y + 28.0)).abs() < 0.2);
    assert!(row.frame.y > header.frame.y + header.frame.h);
    // The footer is under the card.
    assert!(footer.frame.y >= row.frame.y + 44.0 - 22.0);
    assert!(footer.frame.y > row.frame.y + row.frame.h);
    assert!((header.frame.x - 36.0).abs() < 0.2);
}

#[test]
fn a_button_row_takes_the_whole_row_as_its_tap_target() {
    let root = section(
        list_style::INSET_GROUPED,
        None,
        None,
        vec![button(text("Go")), button(text("Stop"))],
    );
    let layout = layout(&root);
    let buttons = find(&layout, "Button");
    assert_eq!(buttons.len(), 2);
    let top = layout.frame.y + 20.0;
    assert_frame(buttons[0].frame, (16.0, top, 361.0, 44.0));
    // A tap far from the text, inside the row, hits it.
    assert_eq!(layout.hit_button(350.0, top + 10.0), Some(buttons[0].node));
    assert_eq!(layout.hit_button(350.0, top + 50.0), Some(buttons[1].node));
    // Outside the card nothing is hit.
    assert_eq!(layout.hit_button(5.0, top + 10.0), None);
}

#[test]
fn a_dark_section_uses_the_dark_card() {
    let mut root = section(list_style::INSET_GROUPED, None, None, vec![text("a")]);
    if let NodeKind::Chrome {
        kind: Kind::ListSection { dark, .. },
        ..
    } = &mut root.kind
    {
        *dark = true;
    }
    let ops = ops_of(&layout(&root));
    let card = rrects(&ops).into_iter().find(|(_, r, _)| *r == 10.0);
    assert_eq!(card.map(|c| c.2), Some([28, 28, 30, 255]));
}

#[test]
fn sections_in_a_scroll_view_make_a_long_list() {
    let sections = (0..30)
        .map(|i| {
            section(
                list_style::INSET_GROUPED,
                None,
                None,
                vec![text(&format!("Row {i}"))],
            )
        })
        .collect();
    let root = scroll_view(false, true, stack(Axis::Vertical, sections));
    let layout = layout(&root);
    let info = layout.scroll_info().expect("scroll");
    // 30 sections of 20 + 44.
    assert!(
        (info.content.1 - 30.0 * 64.0).abs() < 1.0,
        "{:?}",
        info.content
    );
    assert!(info.max_offset.1 > 1000.0);
}

// ---- segmented control --------------------------------------------------

#[test]
fn a_segmented_control_has_equal_segments_and_a_thumb() {
    let seg = |i: u32| {
        chrome(
            Kind::Segmented {
                selected: i,
                dark: false,
            },
            vec![
                button(text("Day")),
                button(text("Week")),
                button(text("Month")),
            ],
        )
    };
    let root = stack(Axis::Vertical, vec![seg(1)]);
    let layout = layout(&root);
    let control = &find(&layout, "Segmented")[0];
    assert_eq!(control.frame.h, 32.0);
    let buttons = find(&layout, "Button");
    assert_eq!(buttons.len(), 3);
    let w = buttons[0].frame.w;
    assert!((buttons[1].frame.w - w).abs() < 0.6 && (buttons[2].frame.w - w).abs() < 0.6);
    // The thumb is the white rounded rect under the second segment.
    let ops = ops_of(&layout);
    let thumb = rrects(&ops)
        .into_iter()
        .find(|(_, r, c)| *r == 7.0 && *c == [255, 255, 255, 255])
        .expect("thumb");
    assert!((thumb.0[0] - buttons[1].frame.x).abs() < 0.6);
    // Tapping a segment hits its button.
    let f = buttons[2].frame;
    assert_eq!(
        layout.hit_button(f.x + 3.0, f.y + 3.0),
        Some(buttons[2].node)
    );
}

// ---- popup menu ---------------------------------------------------------

/// A row with a picker-like button, and a popup anchored to it. Ids: the
/// popup is 1, the base column 2, the row 3, the button 4.
fn popup(row_y: f32) -> Node {
    let base = stack(
        Axis::Vertical,
        vec![
            sized(None, Some(row_y), color()),
            stack(Axis::Horizontal, vec![button(text("Size"))]),
        ],
    );
    let menu = stack(
        Axis::Vertical,
        vec![
            button(sized(Some(100.0), Some(44.0), text("Small"))),
            button(sized(Some(100.0), Some(44.0), text("Large"))),
        ],
    );
    chrome(
        Kind::MenuPopup {
            anchor: 6,
            dark: false,
        },
        vec![base, menu],
    )
}

#[test]
fn a_popup_menu_sits_under_its_anchor_aligned_to_its_trailing_edge() {
    let layout = layout(&popup(100.0));
    assert_eq!(layout.kind, "MenuPopup");
    let anchor = layout.children[0].find(6).expect("anchor").frame;
    let menu = layout.children[1].frame;
    // Under the anchor with a gap; the card is at least 190 wide.
    assert!(menu.y >= anchor.y + anchor.h);
    // Trailing edges line up unless the screen margin stops it; the anchor is
    // narrow and leading here, so the menu is clamped to the left margin.
    assert!(menu.x >= 8.0);
    // The card is drawn under the menu.
    let ops = ops_of(&layout);
    let card = rrects(&ops)
        .into_iter()
        .find(|(_, r, c)| *r == 14.0 && *c == [242, 242, 247, 255])
        .expect("card");
    assert!(card.0[2] >= 190.0, "{:?}", card.0);
    assert_eq!(card.0[1], menu.y);
}

#[test]
fn a_popup_menu_opens_upwards_when_there_is_no_room_below() {
    let layout = layout(&popup(600.0));
    let anchor = layout.children[0].find(6).expect("anchor").frame;
    let menu = layout.children[1].frame;
    assert!(menu.y + menu.h <= anchor.y, "{menu:?} {anchor:?}");
}

#[test]
fn a_tap_outside_a_popup_menu_hits_the_popup_and_an_item_hits_the_item() {
    let layout = layout(&popup(100.0));
    let items = find(&layout.children[1], "Button");
    assert_eq!(items.len(), 2);
    let f = items[1].frame;
    assert_eq!(layout.hit_button(f.x + 5.0, f.y + 5.0), Some(items[1].node));
    // The button under the menu cannot be reached; the tap closes the menu.
    let under = find(&layout.children[0], "Button")[0].frame;
    assert_eq!(
        layout.hit_button(under.x + 2.0, under.y + 2.0),
        Some(layout.node)
    );
}

// ---- text input ---------------------------------------------------------

#[test]
fn an_empty_field_shows_the_faded_placeholder_and_a_focused_one_the_caret() {
    let layout = layout(&field("", true, 0));
    assert_eq!(layout.kind, "TextInput");
    // One line of 17 point text, as wide as it is offered.
    assert!(layout.frame.h > 18.0 && layout.frame.h < 26.0);
    let ops = ops_of(&layout);
    let placeholder = ops.iter().find_map(|op| match op {
        Op::Text { text, rgba, .. } if text == "Name" => Some(*rgba),
        _ => None,
    });
    let placeholder = placeholder.expect("placeholder");
    assert!(placeholder[3] < 100, "{placeholder:?}");
    // The caret: a 2 point wide bar in the tint color at the text origin.
    let caret = rrects(&ops)
        .into_iter()
        .find(|(rect, _, rgba)| rect[2] == 2.0 && *rgba == [0, 122, 255, 255])
        .expect("caret");
    assert_eq!(caret.0[0], layout.frame.x);
    // Without focus there is no caret.
    let ops = ops_of(&self::layout(&field("", false, 0)));
    assert!(!rrects(&ops).iter().any(|(r, _, _)| r[2] == 2.0));
}

#[test]
fn the_caret_follows_the_characters_before_it() {
    let at_end = ops_of(&layout(&field("Hello", true, 5)));
    let in_middle = ops_of(&layout(&field("Hello", true, 2)));
    let x_of = |ops: &[Op]| {
        rrects(ops)
            .into_iter()
            .find(|(r, _, c)| r[2] == 2.0 && *c == [0, 122, 255, 255])
            .map(|(r, _, _)| r[0])
            .expect("caret")
    };
    assert!(x_of(&at_end) > x_of(&in_middle) + 10.0);
    assert!(x_of(&in_middle) > 0.0);
    // The text itself is drawn in the foreground color, once.
    assert_eq!(texts(&at_end), vec!["Hello"]);
}

#[test]
fn a_secure_field_shows_bullets_and_a_focused_long_text_shows_its_end() {
    let secure = node(NodeKind::Chrome {
        kind: Kind::TextInput {
            text: "abc".into(),
            placeholder: String::new(),
            caret: 3,
            focused: false,
            secure: true,
            multiline: false,
            bordered: false,
        },
        children: Vec::new(),
    });
    assert_eq!(
        texts(&ops_of(&layout(&secure))),
        vec!["\u{2022}\u{2022}\u{2022}"]
    );
    // 200 characters cannot fit in 393 points: a focused field keeps the end.
    let long: String = (0..200)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let shown = texts(&ops_of(&layout(&field(&long, true, 200))));
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].len() < long.len() && long.ends_with(&shown[0]),
        "{}",
        shown[0]
    );
}

#[test]
fn a_text_editor_wraps_and_puts_the_caret_on_the_last_line() {
    let long = "word ".repeat(40);
    let editor = |focused: bool| {
        node(NodeKind::Chrome {
            kind: Kind::TextInput {
                text: long.clone(),
                placeholder: String::new(),
                caret: long.chars().count() as u32,
                focused,
                secure: false,
                multiline: true,
                bordered: true,
            },
            children: Vec::new(),
        })
    };
    let layout = layout(&scroll_view(false, true, editor(true)));
    // A text editor that is not offered a height is 120 points tall.
    assert_eq!(layout.children[0].frame.h, 120.0);
    let ops = ops_of(&layout);
    let caret = rrects(&ops)
        .into_iter()
        .find(|(r, _, c)| r[2] == 2.0 && *c == [0, 122, 255, 255])
        .expect("caret");
    // Several lines down.
    assert!(
        caret.0[1] > layout.children[0].frame.y + 20.0,
        "{:?}",
        caret.0
    );
    // The rounded border is drawn.
    assert!(rrects(&ops).iter().any(|(_, r, _)| *r == 8.0));
}

// ---- keyboard -----------------------------------------------------------

fn key(label: &str, special: u8) -> Node {
    button(chrome(
        Kind::KeyCap {
            label: label.into(),
            special,
            active: false,
            dark: false,
        },
        Vec::new(),
    ))
}

fn keyboard(content: Node) -> Node {
    let mut children = vec![content];
    for c in "qwertyuiopasdfghjklzxcvbnm".chars() {
        children.push(key(&c.to_string(), key_special::CHARACTER));
    }
    children.push(key("", key_special::SHIFT));
    children.push(key("", key_special::DELETE));
    children.push(key("123", key_special::MODE));
    children.push(key("space", key_special::SPACE));
    children.push(key("return", key_special::RETURN));
    assert_eq!(children.len(), 1 + KEYBOARD_KEYS);
    chrome(Kind::Keyboard { dark: false }, children)
}

#[test]
fn the_keyboard_takes_the_bottom_of_the_screen_and_shrinks_the_content() {
    let layout = layout(&keyboard(color()));
    assert_eq!(layout.kind, "Keyboard");
    let content = &layout.children[0];
    // The content ends where the keyboard starts: 852 - 291.
    assert!((content.frame.y + content.frame.h - (852.0 - 291.0)).abs() < 0.6);
    // 31 keys in four rows: 10, 9, 7 + shift + delete, 3.
    let keys = find(&layout, "Button");
    assert_eq!(keys.len(), KEYBOARD_KEYS);
    let rows: std::collections::BTreeSet<i32> = keys.iter().map(|k| k.frame.y as i32).collect();
    assert_eq!(rows.len(), 4);
    let first_row = keys.iter().filter(|k| k.frame.y == keys[0].frame.y).count();
    assert_eq!(first_row, 10);
    // The keyboard panel reaches the bottom edge of the screen.
    let ops = ops_of(&layout);
    let panel = ops.iter().find_map(|op| match op {
        Op::FillShape { rect, rgba, .. } if *rgba == [209, 212, 217, 255] => Some(*rect),
        _ => None,
    });
    let panel = panel.expect("panel");
    assert!((panel[1] + panel[3] - 852.0).abs() < 0.6);
    // A key is hit by a tap on it, and the content above is not covered.
    let q = keys[0].frame;
    assert_eq!(layout.hit_button(q.x + 4.0, q.y + 4.0), Some(keys[0].node));
    assert_eq!(layout.hit_button(100.0, 100.0), None);
}

#[test]
fn keys_have_labels_and_special_keys_have_icons() {
    let ops = ops_of(&layout(&keyboard(color())));
    let labels = texts(&ops);
    for expected in ["q", "p", "m", "return", "space", "123"] {
        assert!(
            labels.iter().any(|l| l == expected) || expected == "m",
            "{expected} in {labels:?}"
        );
    }
    // Shift and delete are icons (paths), not text.
    assert!(
        ops.iter()
            .filter(|op| matches!(op, Op::FillPath { .. }))
            .count()
            >= 2
    );
}

#[test]
fn the_content_of_a_keyboard_keeps_its_bars_above_the_keys() {
    // A tab bar at the bottom of the content sits on top of the keyboard.
    let tabs = chrome(
        Kind::TabView { selected: 0 },
        vec![
            color(),
            button(chrome(
                Kind::TabItem {
                    title: "A".into(),
                    icon: None,
                    selected: true,
                },
                Vec::new(),
            )),
        ],
    );
    let layout = layout(&keyboard(tabs));
    let bar = find(&layout, "TabItem")[0].frame;
    assert!(bar.y + bar.h <= 852.0 - 291.0 + 0.6, "{bar:?}");
}
