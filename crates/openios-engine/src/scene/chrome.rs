//! Presentation styles of [`super::Kind::Modal`].

/// How a modal is laid out and drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalStyle {
    /// `.sheet`: a card from the bottom edge over a dimmed screen.
    Sheet,
    /// `.fullScreenCover`: covers the whole screen, no dimming.
    Cover,
    /// `.alert`: a centered box over a dimmed screen.
    Alert,
    /// `.confirmationDialog`: buttons at the bottom over a dimmed screen.
    ActionSheet,
}
