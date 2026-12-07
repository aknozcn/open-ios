//! Lists, pickers and text input (P7d): the sections of a `List` or `Form`,
//! the segmented control and the popup menu of a `Picker`, the text field
//! with its caret, and the on-screen keyboard stand-in.
//!
//! Like `chrome`, the engine draws and places; the front-end owns the state
//! (focus, the text, the caret, which menu is open) and only sends the
//! result. The measures are what iOS 17 shows on an iPhone in portrait, as
//! far as they are known: BELIEVED values, not checked on a device. The
//! keyboard in particular is a labelled approximation (no Apple key art, no
//! predictive bar, letters and a few symbols only).

use super::chrome::{Chrome, Deco};
use super::{Content, Layout, LayoutNode, Proposal, Rect, Size};
use crate::icons;
use crate::scene::{key_special, list_style, Alignment, Kind, NodeId, SceneNode, KEYBOARD_KEYS};
use crate::style::{Color, Env, Font, MEDIUM, REGULAR};
use crate::text::{TextBlock, TextOptions};
use crate::EngineError;

/// Height of a list row without content padding.
pub const ROW_MIN: f32 = 44.0;
const ROW_PAD_Y: f32 = 11.0;
/// Space between a card's edge and the content of its rows.
const ROW_PAD_X: f32 = 20.0;
/// Margin around the cards of an inset grouped list.
const INSET_MARGIN: f32 = 16.0;
const CARD_RADIUS: f32 = 10.0;
const HEADER_TOP: f32 = 28.0;
const HEADER_BOTTOM: f32 = 6.0;
const FOOTER_TOP: f32 = 8.0;
const CARD_TOP_GAP: f32 = 20.0;
const PLAIN_HEADER_PAD: f32 = 6.0;
/// Height of a segmented control.
pub const SEGMENTED_HEIGHT: f32 = 32.0;
const SEGMENT_PAD: f32 = 12.0;
/// Width a popup menu has at least.
const MENU_MIN_WIDTH: f32 = 190.0;
const MENU_RADIUS: f32 = 14.0;
const MENU_GAP: f32 = 4.0;
const SCREEN_MARGIN: f32 = 8.0;
/// Height of the keyboard, home indicator area included.
pub const KEYBOARD_HEIGHT: f32 = 291.0;
const KEY_HEIGHT: f32 = 42.0;
const KEY_ROW_PITCH: f32 = 54.0;
const KEY_GAP: f32 = 6.0;
const KEY_SIDE: f32 = 3.0;
const KEYS_TOP: f32 = 12.0;
const KEY_RADIUS: f32 = 5.0;
/// Padding of a rounded-border text field.
const FIELD_PAD: (f32, f32) = (8.0, 6.0);
/// Width of the caret.
const CARET_WIDTH: f32 = 2.0;
/// Height of a `TextEditor` that is not offered one.
const EDITOR_HEIGHT: f32 = 120.0;
/// Width of a text field that is not offered one.
const FIELD_IDEAL_WIDTH: f32 = 120.0;

const WHITE: Color = Color::WHITE;
const DARK_CARD: Color = Color::rgb(28, 28, 30);
const SEPARATOR_DARK: Color = Color {
    r: 84,
    g: 84,
    b: 88,
    a: 153,
};
const TRACK_LIGHT: Color = Color {
    r: 118,
    g: 118,
    b: 128,
    a: 46,
};
const MENU_LIGHT: Color = Color::rgb(242, 242, 247);
const MENU_DARK: Color = Color::rgb(44, 44, 46);
const KEYBOARD_LIGHT: Color = Color::rgb(209, 212, 217);
const KEYBOARD_DARK: Color = Color::rgb(43, 43, 43);
const KEY_SPECIAL_LIGHT: Color = Color::rgb(172, 178, 188);
const KEY_SPECIAL_DARK: Color = Color::rgb(71, 71, 71);
const KEY_PLAIN_DARK: Color = Color::rgb(107, 107, 107);
const KEY_SHADOW: Color = Color {
    r: 0,
    g: 0,
    b: 0,
    a: 64,
};

fn finite(length: Option<f32>, fallback: f32) -> f32 {
    length.filter(|v| v.is_finite()).unwrap_or(fallback)
}

fn rect_deco(rect: Rect, radius: f32, color: Color) -> Deco {
    Deco::Rect {
        rect,
        radius,
        color,
    }
}

/// One row of a section, relative to the section's origin.
struct RowCell {
    id: NodeId,
    /// Where the content goes.
    content: Rect,
    /// The whole row (the tap target of a button).
    row: Rect,
}

struct SectionPlan {
    size: Size,
    /// The width the content of every row is proposed.
    text_w: f32,
    header: Option<(NodeId, Rect)>,
    footer: Option<(NodeId, Rect)>,
    rows: Vec<RowCell>,
    decos: Vec<Deco>,
}

/// Where a key goes, relative to the top-left corner of the screen.
fn key_cells(width: f32, top: f32) -> Vec<Rect> {
    let key_w = (width - 2.0 * KEY_SIDE - 9.0 * KEY_GAP) / 10.0;
    let at = |row: usize, x: f32, w: f32| Rect {
        x,
        y: top + KEYS_TOP + row as f32 * KEY_ROW_PITCH,
        w,
        h: KEY_HEIGHT,
    };
    let mut cells = Vec::with_capacity(KEYBOARD_KEYS);
    // Row 1: ten characters.
    for i in 0..10 {
        cells.push(at(0, KEY_SIDE + i as f32 * (key_w + KEY_GAP), key_w));
    }
    // Row 2: nine characters, centered.
    let span = 9.0 * key_w + 8.0 * KEY_GAP;
    for i in 0..9 {
        cells.push(at(
            1,
            (width - span) / 2.0 + i as f32 * (key_w + KEY_GAP),
            key_w,
        ));
    }
    // Row 3: seven characters, between shift and delete.
    let span = 7.0 * key_w + 6.0 * KEY_GAP;
    for i in 0..7 {
        cells.push(at(
            2,
            (width - span) / 2.0 + i as f32 * (key_w + KEY_GAP),
            key_w,
        ));
    }
    let side = 1.4 * key_w;
    // Shift and delete.
    cells.push(at(2, KEY_SIDE, side));
    cells.push(at(2, width - KEY_SIDE - side, side));
    // Row 4: mode key, space, return.
    let wide = 2.6 * key_w;
    cells.push(at(3, KEY_SIDE, wide));
    let space_x = KEY_SIDE + wide + KEY_GAP;
    cells.push(at(3, space_x, width - KEY_SIDE - wide - KEY_GAP - space_x));
    cells.push(at(3, width - KEY_SIDE - wide, wide));
    cells
}

impl Layout<'_> {
    /// The size of a list section, segmented control, popup menu, text input,
    /// keyboard or key.
    pub(super) fn measure_form(
        &mut self,
        node: &SceneNode,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        Ok(match &node.kind {
            Kind::ListSection { .. } => self.arrange_section(node, proposal, env)?.size,
            Kind::Segmented { .. } => {
                let n = node.children.len().max(1) as f32;
                let mut widest = 0.0f32;
                for &child in &node.children {
                    let size = self.size_that_fits(child, Proposal { w: None, h: None }, env)?;
                    widest = widest.max(size.w);
                }
                let ideal = n * (widest + 2.0 * SEGMENT_PAD) + 4.0;
                Size {
                    w: finite(proposal.w, ideal),
                    h: SEGMENTED_HEIGHT,
                }
            }
            Kind::MenuPopup { .. } => {
                let base = self.child(node, 0)?;
                self.size_that_fits(base, proposal, env)?
            }
            Kind::Keyboard { .. } => Size {
                w: finite(proposal.w, self.screen.w),
                h: finite(proposal.h, self.safe.h),
            },
            Kind::KeyCap { .. } => Size {
                w: finite(proposal.w, 30.0),
                h: finite(proposal.h, KEY_HEIGHT),
            },
            Kind::TextInput {
                text,
                placeholder,
                multiline,
                bordered,
                ..
            } => {
                let (pad_x, pad_y) = if *bordered { FIELD_PAD } else { (0.0, 0.0) };
                let font = env.text_font();
                let line = self.line_height(font)?;
                let h = if *multiline {
                    finite(proposal.h, EDITOR_HEIGHT)
                } else {
                    line + 2.0 * pad_y
                };
                let shown = if text.is_empty() { placeholder } else { text };
                let ideal = if shown.is_empty() {
                    FIELD_IDEAL_WIDTH
                } else {
                    self.field_block(shown, font, None, true)?.width + 2.0 * pad_x + CARET_WIDTH
                };
                Size {
                    w: proposal.w.unwrap_or(ideal),
                    h: self.round_up(h),
                }
            }
            _ => unreachable!("measure_form is only called for form kinds"),
        })
    }

    /// Places a form node: its kind name, what it draws and its children.
    pub(super) fn place_form(
        &mut self,
        node: &SceneNode,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<(&'static str, Content, Vec<LayoutNode>), EngineError> {
        let (kind, chrome, children) = match &node.kind {
            Kind::ListSection { .. } => {
                let (chrome, children) = self.place_section(node, bounds, env)?;
                ("ListSection", chrome, children)
            }
            Kind::Segmented { selected, dark } => {
                let (chrome, children) =
                    self.place_segmented(node, bounds, env, *selected as usize, *dark)?;
                ("Segmented", chrome, children)
            }
            Kind::MenuPopup { anchor, dark } => {
                let (chrome, children) =
                    self.place_menu(node, bounds, proposal, env, *anchor, *dark)?;
                ("MenuPopup", chrome, children)
            }
            Kind::TextInput { .. } => {
                let chrome = self.paint_text_input(node, bounds, env)?;
                ("TextInput", chrome, Vec::new())
            }
            Kind::Keyboard { dark } => {
                let (chrome, children) = self.place_keyboard(node, bounds, env, *dark)?;
                ("Keyboard", chrome, children)
            }
            Kind::KeyCap {
                label,
                special,
                active,
                dark,
            } => {
                let chrome = self.paint_key(node, bounds, env, label, *special, *active, *dark)?;
                ("KeyCap", chrome, Vec::new())
            }
            _ => unreachable!("place_form is only called for form kinds"),
        };
        Ok((kind, Content::Chrome(Box::new(chrome)), children))
    }

    /// The height of one line of text in `font`.
    fn line_height(&mut self, font: Font) -> Result<f32, EngineError> {
        Ok(self.text.layout("Ag", TextOptions::new(font))?.height)
    }

    /// Shaped text of a text field: one line unless `single` is false.
    fn field_block(
        &mut self,
        text: &str,
        font: Font,
        max_width: Option<f32>,
        single: bool,
    ) -> Result<TextBlock, EngineError> {
        let options = TextOptions {
            max_width,
            line_limit: single.then_some(1),
            ..TextOptions::new(font)
        };
        self.text.layout(text, options)
    }

    // ---- list sections ------------------------------------------------

    fn arrange_section(
        &mut self,
        node: &SceneNode,
        proposal: Proposal,
        env: &Env,
    ) -> Result<SectionPlan, EngineError> {
        let Kind::ListSection {
            style,
            header,
            footer,
            dark,
        } = node.kind
        else {
            unreachable!("arrange_section is only called for list sections");
        };
        let env = env.within(None);
        let scale = self.scale;
        let width = finite(proposal.w, self.screen.w);
        let inset = style == list_style::INSET_GROUPED;
        let (card_x, card_w) = if inset {
            (INSET_MARGIN, (width - 2.0 * INSET_MARGIN).max(0.0))
        } else {
            (0.0, width)
        };
        let radius = if inset { CARD_RADIUS } else { 0.0 };
        let plain = style == list_style::PLAIN;
        let card_color = if dark {
            if plain {
                Color::BLACK
            } else {
                DARK_CARD
            }
        } else {
            WHITE
        };
        let separator = if dark { SEPARATOR_DARK } else { Color::DIVIDER };
        let text_w = (card_w - 2.0 * ROW_PAD_X).max(0.0);
        let text_x = card_x + ROW_PAD_X;

        let mut index = 0;
        let mut y = 0.0;
        let mut head = None;
        if header {
            let id = self.child(node, index)?;
            index += 1;
            let size = self.size_that_fits(
                id,
                Proposal {
                    w: Some(text_w),
                    h: None,
                },
                &env,
            )?;
            y += if plain { PLAIN_HEADER_PAD } else { HEADER_TOP };
            head = Some((
                id,
                Rect {
                    x: text_x,
                    y,
                    w: size.w,
                    h: size.h,
                },
            ));
            y += size.h
                + if plain {
                    PLAIN_HEADER_PAD
                } else {
                    HEADER_BOTTOM
                };
        } else if !plain {
            y += CARD_TOP_GAP;
        }
        let foot_id = if footer {
            let id = self.child(node, index)?;
            index += 1;
            Some(id)
        } else {
            None
        };

        // The rows.
        let card_top = y;
        let mut rows = Vec::new();
        let mut decos = Vec::new();
        let row_proposal = Proposal {
            w: Some(text_w),
            h: None,
        };
        for (i, &id) in node.children.iter().skip(index).enumerate() {
            let size = self.size_that_fits(id, row_proposal, &env)?;
            let row_h = (size.h + 2.0 * ROW_PAD_Y).max(ROW_MIN);
            if i > 0 {
                decos.push(rect_deco(
                    Rect {
                        x: text_x,
                        y,
                        w: (card_x + card_w - text_x).max(0.0),
                        h: 1.0 / scale,
                    },
                    0.0,
                    separator,
                ));
            }
            rows.push(RowCell {
                id,
                content: Rect {
                    x: text_x,
                    y: y + (row_h - size.h) / 2.0,
                    w: size.w,
                    h: size.h,
                },
                row: Rect {
                    x: card_x,
                    y,
                    w: card_w,
                    h: row_h,
                },
            });
            y += row_h;
        }
        if !rows.is_empty() {
            decos.insert(
                0,
                rect_deco(
                    Rect {
                        x: card_x,
                        y: card_top,
                        w: card_w,
                        h: y - card_top,
                    },
                    radius,
                    card_color,
                ),
            );
        }

        let mut foot = None;
        if let Some(id) = foot_id {
            let size = self.size_that_fits(
                id,
                Proposal {
                    w: Some(text_w),
                    h: None,
                },
                &env,
            )?;
            y += FOOTER_TOP;
            foot = Some((
                id,
                Rect {
                    x: text_x,
                    y,
                    w: size.w,
                    h: size.h,
                },
            ));
            y += size.h + HEADER_BOTTOM;
        }
        Ok(SectionPlan {
            size: Size { w: width, h: y },
            text_w,
            header: head,
            footer: foot,
            rows,
            decos,
        })
    }

    fn place_section(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let plan = self.arrange_section(
            node,
            Proposal {
                w: Some(b.w),
                h: None,
            },
            env,
        )?;
        let env = env.within(None);
        let scale = self.scale;
        let moved = |r: Rect| Rect {
            x: r.x + b.x,
            y: r.y + b.y,
            ..r
        };
        let mut chrome = Chrome::default();
        for deco in plan.decos {
            if let Deco::Rect {
                rect,
                radius,
                color,
            } = deco
            {
                chrome
                    .decos
                    .push((0, rect_deco(moved(rect).snapped(scale), radius, color)));
            }
        }
        let mut children = Vec::new();
        for (id, rect) in plan.header.iter().chain(plan.footer.iter()) {
            let rect = moved(*rect);
            let proposal = Proposal {
                w: Some(rect.w),
                h: None,
            };
            children.push(self.place(*id, (rect.x, rect.y), proposal, &env)?);
        }
        for cell in &plan.rows {
            let content = moved(cell.content);
            let proposal = Proposal {
                w: Some(plan.text_w),
                h: None,
            };
            let mut placed = self.place(cell.id, (content.x, content.y), proposal, &env)?;
            if placed.kind == "Button" {
                // The whole row is the tap target.
                placed.frame = moved(cell.row).snapped(scale);
            }
            children.push(placed);
        }
        Ok((chrome, children))
    }

    // ---- segmented control --------------------------------------------

    fn place_segmented(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
        selected: usize,
        dark: bool,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let env = env.within(None);
        let scale = self.scale;
        let mut chrome = Chrome::default();
        let n = node.children.len();
        chrome
            .decos
            .push((0, rect_deco(b.snapped(scale), 9.0, TRACK_LIGHT)));
        let mut children = Vec::new();
        if n == 0 {
            return Ok((chrome, children));
        }
        let cell_w = ((b.w - 4.0) / n as f32).max(0.0);
        let cell = |i: usize| Rect {
            x: b.x + 2.0 + i as f32 * cell_w,
            y: b.y + 2.0,
            w: cell_w,
            h: (b.h - 4.0).max(0.0),
        };
        let thumb = if dark { Color::rgb(99, 99, 102) } else { WHITE };
        if selected < n {
            chrome
                .decos
                .push((0, rect_deco(cell(selected).snapped(scale), 7.0, thumb)));
        }
        let divider = Color {
            a: 77,
            ..Color::rgb(60, 60, 67)
        };
        for i in 1..n {
            if i != selected && i - 1 != selected {
                let x = cell(i).x;
                chrome.decos.push((
                    0,
                    rect_deco(
                        Rect {
                            x,
                            y: b.y + 8.0,
                            w: 1.0 / scale,
                            h: (b.h - 16.0).max(0.0),
                        }
                        .snapped(scale),
                        0.0,
                        divider,
                    ),
                ));
            }
        }
        for (i, &id) in node.children.iter().enumerate() {
            let rect = cell(i);
            let proposal = Proposal {
                w: Some(rect.w),
                h: Some(rect.h),
            };
            let size = self.size_that_fits(id, proposal, &env)?;
            let mut placed =
                self.place(id, rect.aligned(size, Alignment::CENTER), proposal, &env)?;
            if placed.kind == "Button" {
                placed.frame = rect.snapped(scale);
            }
            children.push(placed);
        }
        Ok((chrome, children))
    }

    // ---- popup menu ---------------------------------------------------

    fn place_menu(
        &mut self,
        node: &SceneNode,
        b: Rect,
        proposal: Proposal,
        env: &Env,
        anchor: NodeId,
        dark: bool,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let scale = self.scale;
        let mut chrome = Chrome {
            modal: Some(true),
            ..Chrome::default()
        };
        let base_id = self.child(node, 0)?;
        let menu = self.child(node, 1)?;
        let base = self.place(base_id, (b.x, b.y), proposal, env)?;
        let anchor_frame = base.find(anchor).map(|n| n.frame);
        let mut children = vec![base];

        let screen_w = self.screen.w;
        let window = self.window_safe;
        let max_w = (screen_w - 2.0 * SCREEN_MARGIN).max(0.0);
        let ideal = self.size_that_fits(menu, Proposal { w: None, h: None }, env)?;
        let w = ideal.w.max(MENU_MIN_WIDTH).min(max_w);
        let inner = Proposal {
            w: Some(w),
            h: None,
        };
        let size = self.size_that_fits(menu, inner, env)?;
        // The card is as wide as the menu was offered, whatever it fills.
        let size = Size {
            w: w.max(size.w),
            h: size.h,
        };
        let room_top = window.y + SCREEN_MARGIN;
        let room_bottom = window.y + window.h - SCREEN_MARGIN;
        let (x, y) = match anchor_frame {
            Some(a) => {
                let x = (a.x + a.w - size.w)
                    .min(screen_w - SCREEN_MARGIN - size.w)
                    .max(SCREEN_MARGIN);
                let below = a.y + a.h + MENU_GAP;
                let y = if below + size.h <= room_bottom {
                    below
                } else {
                    (a.y - MENU_GAP - size.h).max(room_top)
                };
                (x, y)
            }
            None => ((screen_w - size.w) / 2.0, room_top),
        };
        let card = Rect {
            x,
            y,
            w: size.w,
            h: size.h,
        };
        // A hairline halo stands in for the shadow.
        chrome.decos.push((
            1,
            rect_deco(
                Rect {
                    x: card.x - 1.0,
                    y: card.y - 1.0,
                    w: card.w + 2.0,
                    h: card.h + 2.0,
                }
                .snapped(scale),
                MENU_RADIUS + 1.0,
                Color {
                    a: 28,
                    ..Color::BLACK
                },
            ),
        ));
        chrome.decos.push((
            1,
            rect_deco(
                card.snapped(scale),
                MENU_RADIUS,
                if dark { MENU_DARK } else { MENU_LIGHT },
            ),
        ));
        let placed = self.place(menu, (card.x, card.y), inner, env)?;
        children.push(placed);
        Ok((chrome, children))
    }

    // ---- text input ---------------------------------------------------

    fn paint_text_input(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
    ) -> Result<Chrome, EngineError> {
        let Kind::TextInput {
            text,
            placeholder,
            caret,
            focused,
            secure,
            multiline,
            bordered,
        } = &node.kind
        else {
            unreachable!("paint_text_input is only called for text inputs");
        };
        let scale = self.scale;
        let font = env.text_font();
        let line = self.line_height(font)?;
        let (pad_x, pad_y) = if *bordered { FIELD_PAD } else { (0.0, 0.0) };
        let mut chrome = Chrome::default();
        if *bordered {
            chrome
                .decos
                .push((0, rect_deco(b.snapped(scale), 8.0, Color::DIVIDER)));
            let inner = Rect {
                x: b.x + 1.0,
                y: b.y + 1.0,
                w: (b.w - 2.0).max(0.0),
                h: (b.h - 2.0).max(0.0),
            };
            chrome
                .decos
                .push((0, rect_deco(inner.snapped(scale), 7.0, WHITE)));
        }
        let inner_w = (b.w - 2.0 * pad_x - CARET_WIDTH).max(0.0);
        let origin = (b.x + pad_x, b.y + pad_y);

        let chars: Vec<char> = text.chars().collect();
        let caret_at = (*caret as usize).min(chars.len());
        let shown: String = if *secure {
            "\u{2022}".repeat(chars.len())
        } else {
            text.clone()
        };
        let shown_chars: Vec<char> = shown.chars().collect();

        if shown.is_empty() {
            if !placeholder.is_empty() {
                let block = self.field_block(placeholder, font, Some(inner_w), !*multiline)?;
                self.report_missing(&block, node.span);
                chrome.decos.push((
                    0,
                    Deco::Text {
                        block,
                        origin,
                        color: env.foreground().faded(0.3),
                    },
                ));
            }
            if *focused {
                chrome
                    .decos
                    .push((0, caret_deco(origin.0, origin.1, line, env)));
            }
            return Ok(chrome);
        }

        if *multiline {
            let block = self.field_block(&shown, font, Some(inner_w), false)?;
            self.report_missing(&block, node.span);
            if *focused {
                // The caret sits after the characters before it: lay the
                // prefix out with a marker so a trailing newline counts.
                let prefix: String = shown_chars[..caret_at].iter().collect();
                let marked = format!("{prefix}x");
                let measured = self.field_block(&marked, font, Some(inner_w), false)?;
                let mark = self.field_block("x", font, None, true)?.width;
                let x = (measured.last_line_width() - mark).max(0.0);
                let y = (measured.line_count().max(1) - 1) as f32 * line;
                chrome
                    .decos
                    .push((0, caret_deco(origin.0 + x, origin.1 + y, line, env)));
            }
            chrome.decos.push((
                0,
                Deco::Text {
                    block,
                    origin,
                    color: env.foreground(),
                },
            ));
            return Ok(chrome);
        }

        // One line. A focused field shows the end of what was typed when it
        // does not fit, as iOS does; an unfocused one is cut with an ellipsis.
        let mut start = 0;
        if *focused {
            while start < caret_at {
                let tail: String = shown_chars[start..].iter().collect();
                if self.field_block(&tail, font, None, true)?.width <= inner_w {
                    break;
                }
                start += 1;
            }
        }
        let visible: String = shown_chars[start..].iter().collect();
        let options_width = (!*focused).then_some(inner_w);
        let block = self.field_block(&visible, font, options_width, true)?;
        self.report_missing(&block, node.span);
        if *focused {
            let prefix: String = shown_chars[start..caret_at].iter().collect();
            let x = if prefix.is_empty() {
                0.0
            } else {
                self.field_block(&prefix, font, None, true)?.width
            };
            chrome
                .decos
                .push((0, caret_deco(origin.0 + x, origin.1, line, env)));
        }
        chrome.decos.push((
            0,
            Deco::Text {
                block,
                origin,
                color: env.foreground(),
            },
        ));
        Ok(chrome)
    }

    // ---- keyboard -----------------------------------------------------

    fn place_keyboard(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
        dark: bool,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let scale = self.scale;
        let mut chrome = Chrome::default();
        let env = env.within(None);
        let content = self.child(node, 0)?;
        let top = (self.screen.h - KEYBOARD_HEIGHT).max(b.y);
        let area = Rect {
            x: b.x,
            y: b.y,
            w: b.w,
            h: (top - b.y).max(0.0),
        };
        let inner = Proposal {
            w: Some(area.w),
            h: Some(area.h),
        };
        // Inside the area the keyboard is the bottom edge of the screen.
        let saved = (self.safe, self.canvas);
        self.safe = Rect {
            h: (top - self.safe.y).max(0.0),
            ..self.safe
        };
        self.canvas = Rect {
            h: top.max(0.0),
            ..self.canvas
        };
        let placed = self.size_that_fits(content, inner, &env).and_then(|size| {
            self.place(content, area.aligned(size, Alignment::CENTER), inner, &env)
        });
        (self.safe, self.canvas) = saved;
        let mut children = vec![placed?];

        let panel = Rect {
            x: 0.0,
            y: top,
            w: self.screen.w,
            h: self.screen.h - top,
        };
        chrome.decos.push((
            1,
            rect_deco(
                panel.snapped(scale),
                0.0,
                if dark { KEYBOARD_DARK } else { KEYBOARD_LIGHT },
            ),
        ));
        let cells = key_cells(self.screen.w, top);
        for (i, &key) in node.children.iter().skip(1).enumerate() {
            let Some(cell) = cells.get(i).copied() else {
                break;
            };
            let proposal = Proposal {
                w: Some(cell.w),
                h: Some(cell.h),
            };
            let mut placed = self.place(key, (cell.x, cell.y), proposal, &env)?;
            placed.frame = cell.snapped(scale);
            children.push(placed);
        }
        Ok((chrome, children))
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_key(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
        label: &str,
        special: u8,
        active: bool,
        dark: bool,
    ) -> Result<Chrome, EngineError> {
        let _ = env;
        let scale = self.scale;
        let mut chrome = Chrome::default();
        let character = special == key_special::CHARACTER || special == key_special::SPACE;
        let fill = match (character, active, dark) {
            (_, true, false) => WHITE,
            (_, true, true) => Color::rgb(235, 235, 240),
            (true, _, false) => WHITE,
            (true, _, true) => KEY_PLAIN_DARK,
            (false, _, false) => KEY_SPECIAL_LIGHT,
            (false, _, true) => KEY_SPECIAL_DARK,
        };
        let ink = if dark && !active { WHITE } else { Color::BLACK };
        // The shadow under a key, then the key.
        chrome.decos.push((
            0,
            rect_deco(
                Rect { y: b.y + 1.0, ..b }.snapped(scale),
                KEY_RADIUS,
                KEY_SHADOW,
            ),
        ));
        chrome
            .decos
            .push((0, rect_deco(b.snapped(scale), KEY_RADIUS, fill)));
        match special {
            key_special::SHIFT | key_special::DELETE => {
                let (name, size) = if special == key_special::SHIFT {
                    let solid = "arrow.up.fill";
                    let name = if active && icons::lookup(solid, icons::Weight::Regular).is_some() {
                        solid
                    } else {
                        "arrow.up"
                    };
                    (name, 22.0)
                } else {
                    ("arrow.left", 22.0)
                };
                chrome.decos.push((
                    0,
                    Deco::Icon {
                        name: name.to_string(),
                        bold: false,
                        origin: (b.x + (b.w - size) / 2.0, b.y + (b.h - size) / 2.0),
                        size,
                        color: ink,
                    },
                ));
            }
            _ => {
                if !label.is_empty() {
                    let font = if character && special != key_special::SPACE {
                        Font::new(22.0, REGULAR)
                    } else {
                        Font::new(16.0, MEDIUM)
                    };
                    let options = TextOptions {
                        max_width: Some(b.w),
                        line_limit: Some(1),
                        ..TextOptions::new(font)
                    };
                    let block = self.text.layout(label, options)?;
                    self.report_missing(&block, node.span);
                    let origin = (
                        b.x + (b.w - block.width) / 2.0,
                        b.y + (b.h - block.height) / 2.0,
                    );
                    chrome.decos.push((
                        0,
                        Deco::Text {
                            block,
                            origin,
                            color: ink,
                        },
                    ));
                }
            }
        }
        Ok(chrome)
    }
}

fn caret_deco(x: f32, y: f32, height: f32, env: &Env) -> Deco {
    rect_deco(
        Rect {
            x,
            y,
            w: CARET_WIDTH,
            h: height,
        },
        1.0,
        env.tint(),
    )
}
