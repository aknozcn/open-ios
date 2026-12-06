//! Navigation and presentation chrome: the navigation bar of a
//! `NavigationStack` page, the tab bar of a `TabView`, and the layer that a
//! sheet, alert or confirmation dialog is drawn in.
//!
//! The engine draws the chrome (bars, cards, separators, chevrons, tab icons);
//! the front-end owns the state (which page, which tab, what is presented) and
//! only sends the result. Every measure below is what iOS 17 and later show on
//! an iPhone in portrait; they are BELIEVED values, not checked on a device.

use super::{Content, Layout, LayoutNode, Proposal, Rect, Size, EDGE_SLACK};
use crate::icons;
use crate::scene::{Alignment, Kind, ModalStyle, NodeId, SceneNode};
use crate::style::{Color, Env, EnvValue, Font, BOLD, MEDIUM, REGULAR, SEMIBOLD};
use crate::text::{TextBlock, TextOptions};
use crate::EngineError;

/// Height of a navigation bar below the status bar.
pub const NAV_BAR_HEIGHT: f32 = 44.0;
/// Height of the large title area under the bar.
pub const LARGE_TITLE_HEIGHT: f32 = 52.0;
/// Height of a tab bar above the home indicator area.
pub const TAB_BAR_HEIGHT: f32 = 49.0;
/// Corner radius of a sheet.
pub const SHEET_RADIUS: f32 = 10.0;
/// Corner radius of an alert and of the groups of a confirmation dialog.
pub const DIALOG_RADIUS: f32 = 14.0;
/// Width of an alert.
pub const ALERT_WIDTH: f32 = 270.0;
const ALERT_ROW: f32 = 44.0;
const ACTION_ROW: f32 = 57.0;
/// Gap between the groups of a confirmation dialog, and to the screen edges.
const ACTION_GAP: f32 = 8.0;
/// Distance of the bar items from the screen edges.
const BAR_MARGIN: f32 = 16.0;
const BACK_MARGIN: f32 = 8.0;
const CHEVRON_BOX: f32 = 22.0;
const TAB_ICON: f32 = 25.0;

/// The bar material, flattened to an opaque color.
pub const BAR_BACKGROUND: Color = Color::rgb(249, 249, 249);
/// What is behind a dialog.
pub const DIALOG_BACKGROUND: Color = Color::rgb(242, 242, 242);
/// What is dimmed behind a sheet, an alert and a confirmation dialog.
pub const DIM: Color = Color {
    r: 0,
    g: 0,
    b: 0,
    a: 102,
};
const TAB_INACTIVE: Color = Color::rgb(0x8E, 0x8E, 0x93);

/// Something the chrome of a node draws itself.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum Deco {
    Rect {
        rect: Rect,
        radius: f32,
        color: Color,
    },
    Text {
        block: TextBlock,
        origin: (f32, f32),
        color: Color,
    },
    Icon {
        name: String,
        bold: bool,
        origin: (f32, f32),
        size: f32,
        color: Color,
    },
}

/// What a chrome node draws, and how it takes taps.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct Chrome {
    /// Drawn before child `n` (`n` = the child count: after all children).
    pub decos: Vec<(usize, Deco)>,
    /// `Some(dismiss)` for a modal: taps never reach its first child; with
    /// `dismiss`, a tap outside the presented view hits the node itself.
    pub modal: Option<bool>,
}

fn finite(length: Option<f32>, fallback: f32) -> f32 {
    length.filter(|v| v.is_finite()).unwrap_or(fallback)
}

/// A hairline is one device pixel.
fn hairline(rect_x: f32, y: f32, w: f32, scale: f32) -> Rect {
    Rect {
        x: rect_x,
        y,
        w,
        h: 1.0 / scale,
    }
}

/// Where one child of a dialog goes, relative to the dialog's origin.
struct Cell {
    id: NodeId,
    rect: Rect,
    /// A button fills its cell (its whole row is the tap target).
    button: bool,
}

struct DialogPlan {
    size: Size,
    cells: Vec<Cell>,
    decos: Vec<Deco>,
}

impl Layout<'_> {
    /// The size of a chrome node, or `None` if `kind` is not chrome.
    pub(super) fn measure_chrome(
        &mut self,
        node: &SceneNode,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Option<Size>, EngineError> {
        Ok(Some(match &node.kind {
            Kind::NavPage { .. } | Kind::TabView { .. } => Size {
                w: finite(proposal.w, self.screen.w),
                h: finite(proposal.h, self.safe.h),
            },
            Kind::Modal { .. } => {
                let base = self.child(node, 0)?;
                self.size_that_fits(base, proposal, env)?
            }
            Kind::NavBack { label } => {
                let label = self.label_block(label.as_deref(), proposal)?;
                let width = CHEVRON_BOX + label.as_ref().map_or(0.0, |l| 2.0 + l.width);
                Size {
                    w: proposal.w.map_or(width, |w| width.min(w.max(CHEVRON_BOX))),
                    h: finite(proposal.h, NAV_BAR_HEIGHT).min(NAV_BAR_HEIGHT),
                }
            }
            Kind::TabItem { .. } => Size {
                w: finite(proposal.w, 75.0),
                h: finite(proposal.h, TAB_BAR_HEIGHT),
            },
            Kind::Dialog { .. } => self.arrange_dialog(node, proposal, env)?.size,
            _ => return Ok(None),
        }))
    }

    /// Places a chrome node: its kind name, what it draws and its children.
    /// `bounds` is the node's frame before snapping.
    pub(super) fn place_chrome(
        &mut self,
        node: &SceneNode,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<(&'static str, Content, Vec<LayoutNode>), EngineError> {
        let (kind, chrome, children) = match &node.kind {
            Kind::NavPage {
                title,
                large,
                leading,
                trailing,
            } => {
                let (chrome, children) = self.place_nav_page(
                    node,
                    bounds,
                    env,
                    title.as_deref(),
                    *large,
                    *leading,
                    *trailing,
                )?;
                ("NavPage", chrome, children)
            }
            Kind::NavBack { label } => {
                let chrome = self.paint_back(node, bounds, env, label.as_deref())?;
                ("NavBack", chrome, Vec::new())
            }
            Kind::TabView { .. } => {
                let (chrome, children) = self.place_tab_view(node, bounds, env)?;
                ("TabView", chrome, children)
            }
            Kind::TabItem {
                title,
                icon,
                selected,
            } => {
                let chrome =
                    self.paint_tab_item(node, bounds, env, title, icon.as_deref(), *selected)?;
                ("TabItem", chrome, Vec::new())
            }
            Kind::Modal {
                style,
                detent,
                dismiss,
            } => {
                let (chrome, children) =
                    self.place_modal(node, bounds, proposal, env, *style, *detent, *dismiss)?;
                ("Modal", chrome, children)
            }
            Kind::Dialog { .. } => {
                let (chrome, children) = self.place_dialog(node, bounds, env)?;
                ("Dialog", chrome, children)
            }
            _ => unreachable!("place_chrome is only called for chrome kinds"),
        };
        Ok((kind, Content::Chrome(Box::new(chrome)), children))
    }

    /// A single line of chrome text, or `None` for a missing or empty label.
    fn label_block(
        &mut self,
        label: Option<&str>,
        proposal: Proposal,
    ) -> Result<Option<TextBlock>, EngineError> {
        let Some(label) = label.filter(|l| !l.is_empty()) else {
            return Ok(None);
        };
        let options = TextOptions {
            max_width: proposal
                .w
                .filter(|w| w.is_finite())
                .map(|w| (w - CHEVRON_BOX).max(0.0)),
            line_limit: Some(1),
            ..TextOptions::new(Font::new(17.0, REGULAR))
        };
        Ok(Some(self.text.layout(label, options)?))
    }

    fn chrome_text(
        &mut self,
        node: &SceneNode,
        text: &str,
        font: Font,
        max_width: Option<f32>,
    ) -> Result<TextBlock, EngineError> {
        let options = TextOptions {
            max_width,
            line_limit: Some(1),
            ..TextOptions::new(font)
        };
        let block = self.text.layout(text, options)?;
        self.report_missing(&block, node.span);
        Ok(block)
    }

    /// Where a bar that starts at `y` may start painting: up to the top of the
    /// canvas if it touches the top of the safe area (it sits under the
    /// status bar there).
    fn bleed_top(&self, y: f32) -> f32 {
        if (y - self.safe.y).abs() <= EDGE_SLACK {
            self.canvas.y
        } else {
            y
        }
    }

    /// Like `bleed_top` for the bottom edge of a bar that ends at `bottom`.
    fn bleed_bottom(&self, bottom: f32) -> f32 {
        if (bottom - (self.safe.y + self.safe.h)).abs() <= EDGE_SLACK {
            self.canvas.y + self.canvas.h
        } else {
            bottom
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place_nav_page(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
        title: Option<&str>,
        large: bool,
        leading: bool,
        trailing: bool,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let env = env.within(None);
        let scale = self.scale;
        let mut chrome = Chrome::default();
        let mut children = Vec::new();
        let large_title = large && title.is_some();
        let header = NAV_BAR_HEIGHT + if large_title { LARGE_TITLE_HEIGHT } else { 0.0 };
        let bar_bottom = b.y + NAV_BAR_HEIGHT;

        // The bar items first: the title keeps clear of them.
        let item_proposal = Proposal {
            w: Some((b.w * 0.45).max(0.0)),
            h: Some(NAV_BAR_HEIGHT),
        };
        let mut next = 1;
        let mut lead_w = 0.0;
        let mut items = Vec::new();
        if leading {
            let id = self.child(node, next)?;
            next += 1;
            let size = self.size_that_fits(id, item_proposal, &env)?;
            lead_w = BACK_MARGIN + size.w;
            let origin = (b.x + BACK_MARGIN, b.y + (NAV_BAR_HEIGHT - size.h) / 2.0);
            items.push((id, origin));
        }
        let mut trail_w = 0.0;
        if trailing {
            let id = self.child(node, next)?;
            let size = self.size_that_fits(id, item_proposal, &env)?;
            trail_w = BAR_MARGIN + size.w;
            let origin = (
                b.x + b.w - BAR_MARGIN - size.w,
                b.y + (NAV_BAR_HEIGHT - size.h) / 2.0,
            );
            items.push((id, origin));
        }

        if !large_title {
            let top = self.bleed_top(b.y);
            let bar = Rect {
                x: b.x,
                y: top,
                w: b.w,
                h: bar_bottom - top,
            };
            chrome.decos.push((
                0,
                Deco::Rect {
                    rect: bar.snapped(scale),
                    radius: 0.0,
                    color: BAR_BACKGROUND,
                },
            ));
            chrome.decos.push((
                0,
                Deco::Rect {
                    rect: hairline(b.x, bar_bottom - 1.0 / scale, b.w, scale).snapped(scale),
                    radius: 0.0,
                    color: Color::DIVIDER,
                },
            ));
        }
        if let Some(title) = title {
            if large_title {
                let block = self.chrome_text(
                    node,
                    title,
                    Font::new(34.0, BOLD),
                    Some((b.w - 2.0 * BAR_MARGIN).max(0.0)),
                )?;
                let y = bar_bottom + (LARGE_TITLE_HEIGHT - block.height) / 2.0;
                chrome.decos.push((
                    0,
                    Deco::Text {
                        block,
                        origin: (b.x + BAR_MARGIN, y),
                        color: Color::BLACK,
                    },
                ));
            } else {
                let room = b.w - 2.0 * (lead_w.max(trail_w) + BAR_MARGIN);
                let block =
                    self.chrome_text(node, title, Font::new(17.0, SEMIBOLD), Some(room.max(0.0)))?;
                let origin = (
                    b.x + (b.w - block.width) / 2.0,
                    b.y + (NAV_BAR_HEIGHT - block.height) / 2.0,
                );
                chrome.decos.push((
                    0,
                    Deco::Text {
                        block,
                        origin,
                        color: Color::BLACK,
                    },
                ));
            }
        }

        // The content under the bar, centered in what is left.
        let area = Rect {
            x: b.x,
            y: b.y + header,
            w: b.w,
            h: (b.h - header).max(0.0),
        };
        let content = self.child(node, 0)?;
        let proposal = Proposal {
            w: Some(area.w),
            h: Some(area.h),
        };
        let size = self.size_that_fits(content, proposal, &env)?;
        children.push(self.place(
            content,
            area.aligned(size, Alignment::CENTER),
            proposal,
            &env,
        )?);
        for (id, origin) in items {
            children.push(self.place(id, origin, item_proposal, &env)?);
        }
        Ok((chrome, children))
    }

    fn paint_back(
        &mut self,
        node: &SceneNode,
        frame: Rect,
        env: &Env,
        label: Option<&str>,
    ) -> Result<Chrome, EngineError> {
        let color = env.foreground();
        let mut chrome = Chrome::default();
        chrome.decos.push((
            0,
            Deco::Icon {
                name: "chevron.left".to_string(),
                bold: true,
                origin: (frame.x, frame.y + (frame.h - CHEVRON_BOX) / 2.0),
                size: CHEVRON_BOX,
                color,
            },
        ));
        if let Some(label) = label.filter(|l| !l.is_empty()) {
            let room = (frame.w - CHEVRON_BOX - 2.0).max(0.0);
            let block = self.chrome_text(node, label, Font::new(17.0, REGULAR), Some(room))?;
            let origin = (
                frame.x + CHEVRON_BOX + 2.0,
                frame.y + (frame.h - block.height) / 2.0,
            );
            chrome.decos.push((
                0,
                Deco::Text {
                    block,
                    origin,
                    color,
                },
            ));
        }
        Ok(chrome)
    }

    fn place_tab_view(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let env = env.within(None);
        let scale = self.scale;
        let mut chrome = Chrome::default();
        let mut children = Vec::new();
        let bar_y = b.y + (b.h - TAB_BAR_HEIGHT).max(0.0);
        let bottom = self.bleed_bottom(b.y + b.h);
        chrome.decos.push((
            1,
            Deco::Rect {
                rect: Rect {
                    x: b.x,
                    y: bar_y,
                    w: b.w,
                    h: bottom - bar_y,
                }
                .snapped(scale),
                radius: 0.0,
                color: BAR_BACKGROUND,
            },
        ));
        chrome.decos.push((
            1,
            Deco::Rect {
                rect: hairline(b.x, bar_y, b.w, scale).snapped(scale),
                radius: 0.0,
                color: Color::DIVIDER,
            },
        ));
        if let Some(&content) = node.children.first() {
            let area = Rect {
                x: b.x,
                y: b.y,
                w: b.w,
                h: (bar_y - b.y).max(0.0),
            };
            let proposal = Proposal {
                w: Some(area.w),
                h: Some(area.h),
            };
            let size = self.size_that_fits(content, proposal, &env)?;
            children.push(self.place(
                content,
                area.aligned(size, Alignment::CENTER),
                proposal,
                &env,
            )?);
        }
        let tabs = node.children.len().saturating_sub(1);
        for (i, &button) in node.children.iter().skip(1).enumerate() {
            let cell = Rect {
                x: b.x + b.w * i as f32 / tabs as f32,
                y: bar_y,
                w: b.w / tabs as f32,
                h: TAB_BAR_HEIGHT,
            };
            let proposal = Proposal {
                w: Some(cell.w),
                h: Some(cell.h),
            };
            let mut placed = self.place(button, (cell.x, cell.y), proposal, &env)?;
            // The whole cell is the tap target.
            placed.frame = cell.snapped(scale);
            children.push(placed);
        }
        Ok((chrome, children))
    }

    fn paint_tab_item(
        &mut self,
        node: &SceneNode,
        frame: Rect,
        env: &Env,
        title: &str,
        icon: Option<&str>,
        selected: bool,
    ) -> Result<Chrome, EngineError> {
        let color = if selected {
            env.foreground()
        } else {
            TAB_INACTIVE
        };
        let mut chrome = Chrome::default();
        let block = if title.is_empty() {
            None
        } else {
            let room = (frame.w - 4.0).max(0.0);
            Some(self.chrome_text(node, title, Font::new(10.0, MEDIUM), Some(room))?)
        };
        // A selected tab shows the solid variant of its icon when there is one.
        let icon = icon.map(|name| {
            let solid = format!("{name}.fill");
            if selected
                && !name.ends_with(".fill")
                && icons::lookup(&solid, icons::Weight::Regular).is_some()
            {
                solid
            } else {
                name.to_string()
            }
        });
        let mid_x = frame.x + frame.w / 2.0;
        match (icon, block) {
            (Some(name), Some(block)) => {
                chrome.decos.push((
                    0,
                    Deco::Icon {
                        name,
                        bold: false,
                        origin: (mid_x - TAB_ICON / 2.0, frame.y + 5.0),
                        size: TAB_ICON,
                        color,
                    },
                ));
                let y = frame.y + frame.h - 4.0 - block.height;
                let x = mid_x - block.width / 2.0;
                chrome.decos.push((
                    0,
                    Deco::Text {
                        block,
                        origin: (x, y),
                        color,
                    },
                ));
            }
            (Some(name), None) => chrome.decos.push((
                0,
                Deco::Icon {
                    name,
                    bold: false,
                    origin: (mid_x - TAB_ICON / 2.0, frame.y + (frame.h - TAB_ICON) / 2.0),
                    size: TAB_ICON,
                    color,
                },
            )),
            (None, Some(block)) => {
                let origin = (
                    mid_x - block.width / 2.0,
                    frame.y + (frame.h - block.height) / 2.0,
                );
                chrome.decos.push((
                    0,
                    Deco::Text {
                        block,
                        origin,
                        color,
                    },
                ));
            }
            (None, None) => {}
        }
        Ok(chrome)
    }

    #[allow(clippy::too_many_arguments)]
    fn place_modal(
        &mut self,
        node: &SceneNode,
        b: Rect,
        proposal: Proposal,
        env: &Env,
        style: ModalStyle,
        detent: f32,
        dismiss: bool,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let scale = self.scale;
        let mut chrome = Chrome {
            modal: Some(dismiss),
            ..Chrome::default()
        };
        let base = self.child(node, 0)?;
        let presented = self.child(node, 1)?;
        let mut children = vec![self.place(base, (b.x, b.y), proposal, env)?];
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            w: self.screen.w,
            h: self.screen.h,
        };
        let window = self.window_safe;
        let window_bottom = screen.h - (window.y + window.h);
        if style != ModalStyle::Cover {
            chrome.decos.push((
                1,
                Deco::Rect {
                    rect: screen,
                    radius: 0.0,
                    color: DIM,
                },
            ));
        }
        match style {
            ModalStyle::Sheet | ModalStyle::Cover => {
                let card = if style == ModalStyle::Cover {
                    screen
                } else {
                    let full = screen.h - window.y;
                    let height = if detent > 0.0 {
                        (screen.h * detent).clamp(1.0, full)
                    } else {
                        full
                    };
                    Rect {
                        x: 0.0,
                        y: screen.h - height,
                        w: screen.w,
                        h: height,
                    }
                };
                let radius = if style == ModalStyle::Cover {
                    0.0
                } else {
                    SHEET_RADIUS
                };
                chrome.decos.push((
                    1,
                    Deco::Rect {
                        rect: Rect {
                            h: card.h + radius,
                            ..card
                        }
                        .snapped(scale),
                        radius,
                        color: Color::WHITE,
                    },
                ));
                // Inside the card the card is the whole screen: the safe area
                // keeps only the home indicator at the bottom.
                let saved = (self.safe, self.canvas);
                self.safe = if style == ModalStyle::Cover {
                    window
                } else {
                    Rect {
                        h: (card.h - window_bottom).max(0.0),
                        ..card
                    }
                };
                self.canvas = card;
                let inner = Proposal {
                    w: Some(card.w),
                    h: Some(card.h),
                };
                let placed = self.size_that_fits(presented, inner, env).and_then(|size| {
                    self.place(presented, card.aligned(size, Alignment::CENTER), inner, env)
                });
                (self.safe, self.canvas) = saved;
                children.push(placed?);
            }
            ModalStyle::Alert => {
                let inner = Proposal {
                    w: Some(screen.w),
                    h: Some(screen.h),
                };
                let size = self.size_that_fits(presented, inner, env)?;
                children.push(self.place(
                    presented,
                    screen.aligned(size, Alignment::CENTER),
                    inner,
                    env,
                )?);
            }
            ModalStyle::ActionSheet => {
                let inner = Proposal {
                    w: Some((screen.w - 2.0 * ACTION_GAP).max(0.0)),
                    h: Some(screen.h),
                };
                let size = self.size_that_fits(presented, inner, env)?;
                let origin = (
                    (screen.w - size.w) / 2.0,
                    window.y + window.h - ACTION_GAP - size.h,
                );
                children.push(self.place(presented, origin, inner, env)?);
            }
        }
        Ok((chrome, children))
    }

    /// Positions of the parts of a dialog relative to its top-left corner.
    fn arrange_dialog(
        &mut self,
        node: &SceneNode,
        proposal: Proposal,
        env: &Env,
    ) -> Result<DialogPlan, EngineError> {
        let Kind::Dialog {
            action_sheet,
            title,
            message,
            cancel_last,
        } = node.kind
        else {
            unreachable!("arrange_dialog is only called for dialogs");
        };
        let env = env.within(None).with(EnvValue::TextAlignment(0.5));
        let width = if action_sheet {
            finite(proposal.w, self.screen.w - 2.0 * ACTION_GAP)
        } else {
            ALERT_WIDTH
        };
        let scale = self.scale;
        let (row, pad) = if action_sheet {
            (ACTION_ROW, 14.0)
        } else {
            (ALERT_ROW, 20.0)
        };
        let mut cells = Vec::new();
        let mut decos = Vec::new();
        let mut index = 0;
        let mut y = 0.0;

        // Title and message, centered.
        let text_proposal = Proposal {
            w: Some((width - 32.0).max(0.0)),
            h: None,
        };
        let mut texts = Vec::new();
        for present in [title, message] {
            if present {
                let id = self.child(node, index)?;
                index += 1;
                texts.push((id, self.size_that_fits(id, text_proposal, &env)?));
            }
        }
        if !texts.is_empty() {
            y = pad;
            for (i, (id, size)) in texts.iter().enumerate() {
                if i > 0 {
                    y += 4.0;
                }
                cells.push(Cell {
                    id: *id,
                    rect: Rect {
                        x: (width - size.w) / 2.0,
                        y,
                        w: size.w,
                        h: size.h,
                    },
                    button: false,
                });
                y += size.h;
            }
            y += pad;
        }

        // Buttons.
        let buttons: Vec<NodeId> = node.children.iter().skip(index).copied().collect();
        let cancel = (action_sheet && cancel_last && !buttons.is_empty())
            .then(|| buttons[buttons.len() - 1]);
        let main = &buttons[..buttons.len() - usize::from(cancel.is_some())];
        let line = |x: f32, y: f32, w: f32, h: f32| Deco::Rect {
            rect: Rect { x, y, w, h }.snapped(scale),
            radius: 0.0,
            color: Color::DIVIDER,
        };
        let main_top = y;
        if !action_sheet && main.len() == 2 {
            // Two alert buttons sit side by side.
            let half = width / 2.0;
            for (i, &id) in main.iter().enumerate() {
                cells.push(Cell {
                    id,
                    rect: Rect {
                        x: half * i as f32,
                        y,
                        w: half,
                        h: row,
                    },
                    button: true,
                });
            }
            if y > 0.0 {
                decos.push(line(0.0, y, width, 1.0 / scale));
            }
            decos.push(line(half, y, 1.0 / scale, row));
            y += row;
        } else {
            for &id in main {
                if y > 0.0 {
                    decos.push(line(0.0, y, width, 1.0 / scale));
                }
                cells.push(Cell {
                    id,
                    rect: Rect {
                        x: 0.0,
                        y,
                        w: width,
                        h: row,
                    },
                    button: true,
                });
                y += row;
            }
        }
        let mut group_decos = Vec::new();
        if y > main_top || main_top > 0.0 {
            group_decos.push(Deco::Rect {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: width,
                    h: y,
                },
                radius: DIALOG_RADIUS,
                color: DIALOG_BACKGROUND,
            });
        }
        if let Some(id) = cancel {
            y += ACTION_GAP;
            group_decos.push(Deco::Rect {
                rect: Rect {
                    x: 0.0,
                    y,
                    w: width,
                    h: row,
                },
                radius: DIALOG_RADIUS,
                color: DIALOG_BACKGROUND,
            });
            cells.push(Cell {
                id,
                rect: Rect {
                    x: 0.0,
                    y,
                    w: width,
                    h: row,
                },
                button: true,
            });
            y += row;
        }
        // The group backgrounds go under the separators.
        group_decos.extend(decos);
        Ok(DialogPlan {
            size: Size { w: width, h: y },
            cells,
            decos: group_decos,
        })
    }

    fn place_dialog(
        &mut self,
        node: &SceneNode,
        b: Rect,
        env: &Env,
    ) -> Result<(Chrome, Vec<LayoutNode>), EngineError> {
        let proposal = Proposal {
            w: Some(b.w),
            h: None,
        };
        let plan = self.arrange_dialog(node, proposal, env)?;
        let scale = self.scale;
        let env = env.within(None).with(EnvValue::TextAlignment(0.5));
        let mut chrome = Chrome::default();
        let moved = |rect: Rect| Rect {
            x: rect.x + b.x,
            y: rect.y + b.y,
            ..rect
        };
        for deco in plan.decos {
            chrome.decos.push((
                0,
                match deco {
                    Deco::Rect {
                        rect,
                        radius,
                        color,
                    } => Deco::Rect {
                        rect: moved(rect).snapped(scale),
                        radius,
                        color,
                    },
                    other => other,
                },
            ));
        }
        // Children go in scene order: titles first, then the buttons.
        let mut children = Vec::new();
        for cell in &plan.cells {
            let rect = moved(cell.rect);
            let inner = Proposal {
                w: Some(rect.w),
                h: Some(rect.h),
            };
            let size = self.size_that_fits(cell.id, inner, &env)?;
            let mut placed =
                self.place(cell.id, rect.aligned(size, Alignment::CENTER), inner, &env)?;
            if cell.button {
                placed.frame = rect.snapped(scale);
            }
            children.push(placed);
        }
        Ok((chrome, children))
    }
}
