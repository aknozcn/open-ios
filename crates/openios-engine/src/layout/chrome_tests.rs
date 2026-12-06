//! Navigation and presentation chrome (P7c) on the iPhone 16: safe rect
//! `0, 59, 393, 759`, screen 393 x 852.

use super::scroll_tests::{assert_frame, color, find, lay, layout, node, ops_of, scene_of, sized};
use super::*;
use crate::display::{DisplayList, Op};
use crate::scene::nested::{Node, NodeKind};
use crate::scene::ModalStyle;

const SAFE_TOP: f32 = 59.0;
const SAFE_HEIGHT: f32 = 759.0;

fn chrome(kind: Kind, children: Vec<Node>) -> Node {
    node(NodeKind::Chrome { kind, children })
}

fn button(label: Node) -> Node {
    node(NodeKind::Button {
        label: Box::new(label),
    })
}

fn nav_page(
    title: Option<&str>,
    large: bool,
    content: Node,
    leading: Option<Node>,
    trailing: Option<Node>,
) -> Node {
    let mut children = vec![content];
    let (has_leading, has_trailing) = (leading.is_some(), trailing.is_some());
    children.extend(leading);
    children.extend(trailing);
    chrome(
        Kind::NavPage {
            title: title.map(str::to_string),
            large,
            leading: has_leading,
            trailing: has_trailing,
        },
        children,
    )
}

fn tab_view(selected: u32, content: Node, tabs: &[(&str, Option<&str>)]) -> Node {
    let mut children = vec![content];
    for (i, (title, icon)) in tabs.iter().enumerate() {
        children.push(button(chrome(
            Kind::TabItem {
                title: (*title).to_string(),
                icon: icon.map(str::to_string),
                selected: i as u32 == selected,
            },
            Vec::new(),
        )));
    }
    chrome(Kind::TabView { selected }, children)
}

fn modal(style: ModalStyle, detent: f32, dismiss: bool, base: Node, presented: Node) -> Node {
    chrome(
        Kind::Modal {
            style,
            detent,
            dismiss,
        },
        vec![base, presented],
    )
}

fn dialog(
    action_sheet: bool,
    title: bool,
    message: bool,
    cancel_last: bool,
    children: Vec<Node>,
) -> Node {
    chrome(
        Kind::Dialog {
            action_sheet,
            title,
            message,
            cancel_last,
        },
        children,
    )
}

fn label(text: &str) -> Node {
    node(NodeKind::Text {
        content: text.into(),
    })
}

#[test]
fn a_large_title_page_leaves_96_points_for_the_bar() {
    let root = nav_page(Some("Home"), true, color(), None, None);
    let layout = layout(&root);
    assert_eq!(layout.kind, "NavPage");
    assert_frame(layout.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT));
    let content = &layout.children[0];
    assert_frame(
        content.frame,
        (0.0, SAFE_TOP + 96.0, 393.0, SAFE_HEIGHT - 96.0),
    );
    // A large title bar has no background; the title is one text op, 34 bold.
    let ops = ops_of(&layout);
    let title = ops.iter().find_map(|op| match op {
        Op::Text {
            size, weight, text, ..
        } if text == "Home" => Some((*size, *weight)),
        _ => None,
    });
    assert_eq!(title, Some((34.0, 700)));
}

#[test]
fn an_inline_page_has_a_44_point_bar_that_reaches_under_the_status_bar() {
    let root = nav_page(Some("Home"), false, color(), None, None);
    let layout = layout(&root);
    let content = &layout.children[0];
    assert_frame(
        content.frame,
        (0.0, SAFE_TOP + 44.0, 393.0, SAFE_HEIGHT - 44.0),
    );
    let ops = ops_of(&layout);
    // The bar background starts at the top of the screen.
    let bar = ops.iter().find_map(|op| match op {
        Op::FillShape { rect, rgba, .. } if *rgba == [249, 249, 249, 255] => Some(*rect),
        _ => None,
    });
    assert_eq!(bar, Some([0.0, 0.0, 393.0, SAFE_TOP + 44.0]));
    let title = ops.iter().find_map(|op| match op {
        Op::Text {
            size, weight, text, ..
        } if text == "Home" => Some((*size, *weight)),
        _ => None,
    });
    assert_eq!(title, Some((17.0, 600)));
}

#[test]
fn a_page_without_a_title_still_has_an_inline_bar() {
    let root = nav_page(None, true, color(), None, None);
    let layout = layout(&root);
    assert_frame(
        layout.children[0].frame,
        (0.0, SAFE_TOP + 44.0, 393.0, SAFE_HEIGHT - 44.0),
    );
}

#[test]
fn bar_items_sit_at_the_bar_edges_and_the_back_button_draws_a_chevron() {
    let back = button(chrome(
        Kind::NavBack {
            label: Some("Back".into()),
        },
        Vec::new(),
    ));
    let done = button(label("Done"));
    let root = nav_page(Some("Detail"), false, color(), Some(back), Some(done));
    let layout = layout(&root);
    let buttons = find(&layout, "Button");
    assert_eq!(buttons.len(), 2);
    let (back, done) = (buttons[0], buttons[1]);
    assert!((back.frame.x - 8.0).abs() < 0.2, "{:?}", back.frame);
    assert!(back.frame.h <= 44.0 && back.frame.y >= SAFE_TOP - 0.2);
    assert!(back.frame.w > 22.0, "chevron and label: {:?}", back.frame);
    assert!(
        (done.frame.x + done.frame.w - (393.0 - 16.0)).abs() < 0.6,
        "{:?}",
        done.frame
    );
    let ops = ops_of(&layout);
    assert!(ops
        .iter()
        .any(|op| matches!(op, Op::Icon { name, bold: true, .. } if name == "chevron.left")));
    assert!(ops
        .iter()
        .any(|op| matches!(op, Op::Text { text, .. } if text == "Back")));
    // A tap on the back button hits the button.
    let (x, y) = (back.frame.x + 3.0, back.frame.y + back.frame.h / 2.0);
    assert_eq!(layout.hit_button(x, y), Some(back.node));
}

#[test]
fn a_tab_view_puts_the_bar_at_the_bottom_and_gives_the_rest_to_the_content() {
    let root = tab_view(
        0,
        color(),
        &[("Home", Some("house")), ("Settings", Some("gear"))],
    );
    let (layout, _) = lay(&scene_of(&root));
    assert_eq!(layout.kind, "TabView");
    assert_frame(layout.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT));
    let content = &layout.children[0];
    assert_frame(content.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT - 49.0));
    let buttons = find(&layout, "Button");
    assert_eq!(buttons.len(), 2);
    let bar_y = SAFE_TOP + SAFE_HEIGHT - 49.0;
    assert_frame(buttons[0].frame, (0.0, bar_y, 196.5, 49.0));
    assert_frame(buttons[1].frame, (196.5, bar_y, 196.5, 49.0));
    // A tap anywhere in the cell hits its button.
    assert_eq!(layout.hit_button(300.0, bar_y + 5.0), Some(buttons[1].node));
    let ops = ops_of(&layout);
    // The bar background reaches the bottom of the screen.
    assert!(ops.iter().any(|op| matches!(op,
        Op::FillShape { rect, rgba: [249, 249, 249, 255], .. } if rect[1] == bar_y && rect[1] + rect[3] == 852.0)));
    // The selected tab is tinted and solid, the other gray and outlined.
    let icons: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Icon { name, rgba, .. } => Some((name.as_str(), *rgba)),
            _ => None,
        })
        .collect();
    assert_eq!(
        icons,
        vec![
            ("house.fill", [0, 122, 255, 255]),
            ("gear", [0x8E, 0x8E, 0x93, 255])
        ]
    );
}

#[test]
fn a_nav_page_inside_a_tab_view_keeps_its_bar_at_the_top() {
    let page = nav_page(Some("Inbox"), true, color(), None, None);
    let root = tab_view(0, page, &[("Inbox", None)]);
    let layout = layout(&root);
    let page = &layout.children[0];
    assert_frame(page.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT - 49.0));
    assert_frame(
        page.children[0].frame,
        (0.0, SAFE_TOP + 96.0, 393.0, SAFE_HEIGHT - 49.0 - 96.0),
    );
}

#[test]
fn a_sheet_covers_the_screen_below_the_status_bar_and_blocks_the_base() {
    let base = button(color());
    let presented = button(color());
    let root = modal(ModalStyle::Sheet, 0.0, true, base, presented);
    let layout = layout(&root);
    assert_eq!(layout.kind, "Modal");
    let presented = &layout.children[1];
    assert_frame(presented.frame, (0.0, SAFE_TOP, 393.0, 852.0 - SAFE_TOP));
    // Inside the card: the presented button. Above it: the dimmed base, whose
    // button must not be hit; with `dismiss` the modal itself is.
    assert_eq!(layout.hit_button(100.0, 400.0), Some(presented.node));
    assert_eq!(layout.hit_button(100.0, 30.0), Some(layout.node));
    let ops = ops_of(&layout);
    assert!(ops.iter().any(|op| matches!(op,
        Op::FillShape { rect, rgba: [0, 0, 0, 102], .. } if *rect == [0.0, 0.0, 393.0, 852.0])));
    assert!(ops.iter().any(|op| matches!(op,
        Op::FillRRect { rect, radius, rgba: [255, 255, 255, 255] } if rect[1] == SAFE_TOP && *radius == 10.0)));
}

#[test]
fn a_modal_without_dismiss_swallows_taps_outside_the_presented_view() {
    let base = button(color());
    let presented = sized(Some(100.0), Some(100.0), button(color()));
    let root = modal(ModalStyle::Alert, 0.0, false, base, presented);
    let layout = layout(&root);
    assert_eq!(layout.hit_button(10.0, 10.0), None);
    let inner = &layout.children[1];
    let (x, y) = (inner.frame.x + 5.0, inner.frame.y + 5.0);
    assert!(layout.hit_button(x, y).is_some());
}

#[test]
fn a_medium_sheet_is_half_the_screen_high() {
    let root = modal(ModalStyle::Sheet, 0.5, true, color(), color());
    let layout = layout(&root);
    assert_frame(layout.children[1].frame, (0.0, 426.0, 393.0, 426.0));
}

#[test]
fn a_full_screen_cover_has_no_dimming() {
    let root = modal(ModalStyle::Cover, 0.0, false, color(), color());
    let layout = layout(&root);
    assert_frame(layout.children[1].frame, (0.0, 0.0, 393.0, 852.0));
    let ops = ops_of(&layout);
    assert!(!ops.iter().any(|op| matches!(
        op,
        Op::FillShape {
            rgba: [0, 0, 0, 102],
            ..
        }
    )));
}

#[test]
fn a_nav_page_in_a_sheet_does_not_paint_above_the_card() {
    let page = nav_page(Some("Edit"), false, color(), None, None);
    let root = modal(ModalStyle::Sheet, 0.0, true, color(), page);
    let layout = layout(&root);
    let ops = ops_of(&layout);
    let bar = ops.iter().find_map(|op| match op {
        Op::FillShape { rect, rgba, .. } if *rgba == [249, 249, 249, 255] => Some(*rect),
        _ => None,
    });
    assert_eq!(bar, Some([0.0, SAFE_TOP, 393.0, 44.0]));
}

#[test]
fn an_alert_is_270_wide_with_two_buttons_side_by_side() {
    let alert = dialog(
        false,
        true,
        true,
        false,
        vec![
            label("Delete?"),
            label("This cannot be undone."),
            button(label("Cancel")),
            button(label("Delete")),
        ],
    );
    let root = modal(ModalStyle::Alert, 0.0, false, color(), alert);
    let layout = layout(&root);
    let dialog = &layout.children[1];
    assert_eq!(dialog.kind, "Dialog");
    assert!((dialog.frame.w - 270.0).abs() < 0.2);
    let centre_x = dialog.frame.x + dialog.frame.w / 2.0;
    let centre_y = dialog.frame.y + dialog.frame.h / 2.0;
    assert!(
        (centre_x - 196.5).abs() < 0.6 && (centre_y - 426.0).abs() < 0.6,
        "{:?}",
        dialog.frame
    );
    let buttons = find(dialog, "Button");
    assert_eq!(buttons.len(), 2);
    assert!((buttons[0].frame.w - 135.0).abs() < 0.6 && (buttons[0].frame.h - 44.0).abs() < 0.6);
    assert!((buttons[0].frame.y - buttons[1].frame.y).abs() < 0.2);
    assert!(buttons[1].frame.x > buttons[0].frame.x);
    // The whole cell is the tap target, not just the label.
    let (x, y) = (buttons[1].frame.x + 2.0, buttons[1].frame.y + 2.0);
    assert_eq!(layout.hit_button(x, y), Some(buttons[1].node));
    // The card is a 14 pt rounded rectangle.
    let ops = ops_of(&layout);
    assert!(ops.iter().any(|op| matches!(op,
        Op::FillRRect { radius, rgba: [242, 242, 242, 255], .. } if *radius == 14.0)));
}

#[test]
fn three_alert_buttons_stack() {
    let alert = dialog(
        false,
        true,
        false,
        false,
        vec![
            label("Title"),
            button(label("A")),
            button(label("B")),
            button(label("C")),
        ],
    );
    let layout = layout(&modal(ModalStyle::Alert, 0.0, false, color(), alert));
    let buttons = find(&layout.children[1], "Button");
    assert_eq!(buttons.len(), 3);
    assert!((buttons[1].frame.y - buttons[0].frame.y - 44.0).abs() < 0.6);
    assert!((buttons[0].frame.w - 270.0).abs() < 0.6);
}

#[test]
fn a_confirmation_dialog_sits_at_the_bottom_with_the_cancel_button_apart() {
    let sheet = dialog(
        true,
        true,
        false,
        true,
        vec![
            label("Choose"),
            button(label("Share")),
            button(label("Delete")),
            button(label("Cancel")),
        ],
    );
    let layout = layout(&modal(ModalStyle::ActionSheet, 0.0, true, color(), sheet));
    let dialog = &layout.children[1];
    assert!((dialog.frame.x - 8.0).abs() < 0.2 && (dialog.frame.w - 377.0).abs() < 0.2);
    // 8 above the home indicator area.
    assert!((dialog.frame.y + dialog.frame.h - (852.0 - 34.0 - 8.0)).abs() < 0.6);
    let buttons = find(dialog, "Button");
    assert_eq!(buttons.len(), 3);
    assert!((buttons[0].frame.h - 57.0).abs() < 0.6);
    // The cancel button is 8 below the others.
    let gap = buttons[2].frame.y - (buttons[1].frame.y + buttons[1].frame.h);
    assert!((gap - 8.0).abs() < 0.6, "{gap}");
}

#[test]
fn chrome_icons_survive_the_display_list_wire_format() {
    let list = DisplayList {
        width: 10.0,
        height: 10.0,
        background: [255, 255, 255, 255],
        ops: vec![Op::Icon {
            origin: (1.0, 2.0),
            size: 25.0,
            bold: true,
            rgba: [1, 2, 3, 4],
            name: "house.fill".into(),
        }],
    };
    let bytes = list.encode();
    assert_eq!(DisplayList::parse(&bytes).expect("parse"), list);
}

#[test]
fn a_nav_page_needs_a_child_per_flag() {
    let mut scene = Scene::new();
    let bad = chrome(
        Kind::NavPage {
            title: None,
            large: false,
            leading: true,
            trailing: false,
        },
        vec![color()],
    );
    assert!(scene.commit(bad.to_transaction()).is_err());
}
