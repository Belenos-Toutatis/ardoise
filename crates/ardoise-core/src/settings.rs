//! Portable settings stored in `ardoise.toml`.
//!
//! The file lives next to the executable so it travels with the app. While it cannot be written
//! there (a write-protected stick, a read-only share), a file under `%APPDATA%\Ardoise` stands in
//! for it: it starts from the settings next to the executable and says so (`[stands_in_for]`).
//! As long as it is there it is the one that counts on this computer, so the last choice made
//! here always does. Once the folder can be written, what was changed in it joins the file next
//! to the executable, and it is put away under a name that is never read
//! ([`SettingsStore::update`], [`SettingsStore::settle`]). Which file counts is looked up at
//! each reading: the app and the assistant's server, two processes, always agree.
//!
//! Settings that depend on the computer (such as the library folder, which differs per Nextcloud
//! install) are stored in a `[machines."<NAME>"]` section so several PCs can share one file.
//!
//! Unknown keys are preserved on every write, so a newer or older version of the app on another
//! PC never loses data it does not understand.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ardoise_ink::ShapeTuning;
use serde::{Deserialize, Serialize};

use crate::fsutil::{remove_file_with_retry, rename_with_retry, write_atomic};

/// Interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Follow the system language.
    #[default]
    Auto,
    /// French.
    Fr,
    /// English.
    En,
}

/// Interface theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follow the system theme.
    #[default]
    System,
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
}

/// File format of the automatic export after a sync (SPEC §3.2). Stored as `"off"`, `"pdf"` or
/// `"png"`; any other value (written by a newer version on another PC) loads as
/// [`Unknown`](Self::Unknown), which exports nothing and is written back verbatim, so the
/// settings file shared by every PC stays readable and keeps what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum AutoExportFormat {
    /// No automatic export.
    #[default]
    Off,
    /// One PDF per synced note.
    Pdf,
    /// One PNG per synced note.
    Png,
    /// A value this version does not know, kept as written.
    Unknown(String),
}

impl AutoExportFormat {
    /// Whether notes are exported (not for `Off`, nor for a value this version does not know).
    pub fn is_active(&self) -> bool {
        matches!(self, AutoExportFormat::Pdf | AutoExportFormat::Png)
    }

    /// The format for a program that only knows off / pdf / png: `Off` for an unknown value.
    pub fn known(&self) -> AutoExportFormat {
        if matches!(self, AutoExportFormat::Unknown(_)) {
            AutoExportFormat::Off
        } else {
            self.clone()
        }
    }
}

impl From<String> for AutoExportFormat {
    fn from(text: String) -> Self {
        match text.as_str() {
            "off" => AutoExportFormat::Off,
            "pdf" => AutoExportFormat::Pdf,
            "png" => AutoExportFormat::Png,
            _ => AutoExportFormat::Unknown(text),
        }
    }
}

impl From<AutoExportFormat> for String {
    fn from(format: AutoExportFormat) -> Self {
        match format {
            AutoExportFormat::Off => "off".to_owned(),
            AutoExportFormat::Pdf => "pdf".to_owned(),
            AutoExportFormat::Png => "png".to_owned(),
            AutoExportFormat::Unknown(text) => text,
        }
    }
}

/// Default folder of the automatic exports, relative to the library root.
pub const DEFAULT_AUTO_EXPORT_FOLDER: &str = "Exports";

fn default_auto_export_folder() -> String {
    DEFAULT_AUTO_EXPORT_FOLDER.to_owned()
}

/// Automatic export of each synced note, to read the notes from a phone (SPEC §3.2). Shared by
/// every computer, like the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoExport {
    #[serde(default)]
    pub format: AutoExportFormat,
    /// Sub-folder of the library, `/`-separated.
    #[serde(default = "default_auto_export_folder")]
    pub folder: String,
    /// Keys this version does not know about, kept verbatim.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for AutoExport {
    fn default() -> Self {
        Self {
            format: AutoExportFormat::Off,
            folder: default_auto_export_folder(),
            extra: toml::Table::new(),
        }
    }
}

impl AutoExport {
    /// The folder as a path relative to the library root, or `None` if it is not acceptable:
    /// empty, with a `.` or `..` part, a drive letter or stream (`:`), or inside the library's
    /// own `_ardoise/` folder. Leading, doubled and trailing separators are ignored.
    pub fn relative_folder(&self) -> Option<PathBuf> {
        let mut path = PathBuf::new();
        for part in self.folder.split(['/', '\\']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if part == "." || part == ".." || part.contains(':') {
                return None;
            }
            if path.as_os_str().is_empty()
                && (part.eq_ignore_ascii_case(crate::library::META_DIR)
                    || part.eq_ignore_ascii_case(crate::library::LEGACY_META_DIR))
            {
                return None;
            }
            path.push(part);
        }
        (!path.as_os_str().is_empty()).then_some(path)
    }
}

/// How the tablet is held: the four positions of Wacom Inkspace. The tablet's button and light
/// are on one edge of the body; the position is named after where that edge ends up for the
/// user. Every point the tablet sends is turned by whole quarter turns back to the way up of
/// the page (clockwise, [`quarter_turns`](Self::quarter_turns) times), and a portrait position
/// makes portrait pages (width and height swapped).
///
/// Stored as `"landscape"`, `"landscapeFlipped"`, `"portraitLeft"` or `"portraitRight"`. Files
/// written before the four positions have `hand = "right"` (read as landscape) or
/// `hand = "left"` (the tablet turned half a turn: landscape flipped); any other value loads as
/// landscape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Orientation {
    /// Held as drawn on the tablet, long side across, button at the bottom. Right-handed.
    #[default]
    Landscape,
    /// Half a turn from landscape, button at the top. Left-handed.
    LandscapeFlipped,
    /// A quarter turn clockwise from landscape: long side up, button on the left.
    PortraitLeft,
    /// A quarter turn anticlockwise from landscape: long side up, button on the right.
    PortraitRight,
}

impl Orientation {
    /// Every position, in the order the interface lists them.
    pub const ALL: [Orientation; 4] = [
        Orientation::Landscape,
        Orientation::LandscapeFlipped,
        Orientation::PortraitLeft,
        Orientation::PortraitRight,
    ];

    /// How many clockwise quarter turns bring the tablet's own coordinates to the page's.
    pub fn quarter_turns(self) -> u8 {
        match self {
            Orientation::Landscape => 0,
            Orientation::PortraitLeft => 1,
            Orientation::LandscapeFlipped => 2,
            Orientation::PortraitRight => 3,
        }
    }

    /// The position `turns` clockwise quarter turns (modulo 4) from landscape.
    pub fn from_quarter_turns(turns: u8) -> Self {
        match turns % 4 {
            0 => Orientation::Landscape,
            1 => Orientation::PortraitLeft,
            2 => Orientation::LandscapeFlipped,
            _ => Orientation::PortraitRight,
        }
    }

    /// Quarter turns (clockwise, 0 to 3) that bring a page held in `from` to this position.
    pub fn turns_from(self, from: Orientation) -> u8 {
        (self.quarter_turns() + 4 - from.quarter_turns()) % 4
    }

    /// The tablet is held long side up.
    pub fn is_portrait(self) -> bool {
        self.quarter_turns() % 2 == 1
    }

    /// Size of the page for a tablet drawing area of `width` × `height` (swapped in portrait).
    pub fn page_size(self, width: u32, height: u32) -> (u32, u32) {
        if self.is_portrait() {
            (height, width)
        } else {
            (width, height)
        }
    }
}

impl From<String> for Orientation {
    fn from(text: String) -> Self {
        match text.as_str() {
            "landscapeFlipped" | "left" => Orientation::LandscapeFlipped,
            "portraitLeft" => Orientation::PortraitLeft,
            "portraitRight" => Orientation::PortraitRight,
            _ => Orientation::Landscape,
        }
    }
}

impl From<Orientation> for String {
    fn from(orientation: Orientation) -> Self {
        match orientation {
            Orientation::Landscape => "landscape",
            Orientation::LandscapeFlipped => "landscapeFlipped",
            Orientation::PortraitLeft => "portraitLeft",
            Orientation::PortraitRight => "portraitRight",
        }
        .to_owned()
    }
}

/// How the Xiaomi blackboard is held (SPEC §4.1, `docs/questions.md` Q17): four positions, named
/// after where its two buttons end up for the user (they are on the bottom band of the tablet
/// held upright, under its screen). Ardoise turns what the blackboard writes back to the way up
/// of the page, by [`quarter_turns`](Self::quarter_turns) clockwise quarter turns, and a
/// landscape position makes landscape pages (width and height swapped). The blackboard's own
/// counterpart of the Slate's [`Orientation`], independent of it.
///
/// **Physical meaning** (docs/design/blackboard.md, « Positions »): `ButtonsLeft` is the tablet
/// turned a quarter turn clockwise from upright (its bottom edge, where the buttons are, moves
/// to the left); its pen then writes in its own frame turned a quarter turn clockwise for the
/// user, so its points are turned a quarter turn clockwise to be upright. `ButtonsRight` is the
/// quarter turn anticlockwise (three clockwise), `ButtonsTop` the half turn. The same numbers as
/// `drawingTurns` of `app/ui/src/lib/board-position.ts` (the pictures of the settings).
///
/// Stored as `"buttonsBottom"`, `"buttonsTop"`, `"buttonsRight"` or `"buttonsLeft"` (the same
/// words on the wire, where any other value is refused). In `ardoise.toml`, a file without it
/// (older Ardoise) or with another value loads as [`ButtonsBottom`](Self::ButtonsBottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardPosition {
    /// Upright, as the tablet is drawn: portrait, the buttons on the bottom band. The tablet's
    /// own frame.
    #[default]
    ButtonsBottom,
    /// Half a turn from upright: portrait, the buttons at the top.
    ButtonsTop,
    /// A quarter turn anticlockwise from upright: landscape, the buttons on the right.
    ButtonsRight,
    /// A quarter turn clockwise from upright: landscape, the buttons on the left.
    ButtonsLeft,
}

impl BoardPosition {
    /// Every position, in the order the interface lists them.
    pub const ALL: [BoardPosition; 4] = [
        BoardPosition::ButtonsBottom,
        BoardPosition::ButtonsTop,
        BoardPosition::ButtonsRight,
        BoardPosition::ButtonsLeft,
    ];

    /// How many clockwise quarter turns bring the blackboard's own coordinates to the page's
    /// (and the upright picture of the tablet to this position).
    pub fn quarter_turns(self) -> u8 {
        match self {
            BoardPosition::ButtonsBottom => 0,
            BoardPosition::ButtonsLeft => 1,
            BoardPosition::ButtonsTop => 2,
            BoardPosition::ButtonsRight => 3,
        }
    }

    /// The tablet is held wider than tall (its buttons on a side).
    pub fn is_landscape(self) -> bool {
        self.quarter_turns() % 2 == 1
    }

    /// Size of the page for the tablet's area of `width` × `height` (its own portrait frame;
    /// swapped in a landscape position).
    pub fn page_size(self, width: u32, height: u32) -> (u32, u32) {
        if self.is_landscape() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The word stored for this position (settings, the wire, the notes).
    pub fn name(self) -> &'static str {
        match self {
            BoardPosition::ButtonsBottom => "buttonsBottom",
            BoardPosition::ButtonsTop => "buttonsTop",
            BoardPosition::ButtonsRight => "buttonsRight",
            BoardPosition::ButtonsLeft => "buttonsLeft",
        }
    }

    /// The position stored as `name`; `None` for any other word.
    pub fn from_name(name: &str) -> Option<BoardPosition> {
        BoardPosition::ALL
            .into_iter()
            .find(|position| position.name() == name)
    }
}

/// What the tablet's button does in live mode (SPEC §4.2). Stored as `"newPage"` or
/// `"newLayer"`; any other value loads as a new page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum LiveButton {
    #[default]
    NewPage,
    NewLayer,
}

impl From<String> for LiveButton {
    fn from(text: String) -> Self {
        if text == "newLayer" {
            LiveButton::NewLayer
        } else {
            LiveButton::NewPage
        }
    }
}

impl From<LiveButton> for String {
    fn from(button: LiveButton) -> Self {
        match button {
            LiveButton::NewPage => "newPage".to_owned(),
            LiveButton::NewLayer => "newLayer".to_owned(),
        }
    }
}

fn yes() -> bool {
    true
}

/// The tablet's options (SPEC §4.1, §4.2), shared by every computer like the library.
///
/// The orientation is stored under `orientation`, and also under the legacy `hand` key so that an
/// older Ardoise sharing the file keeps the half turn (it writes `hand` next to the `orientation`
/// it does not know). When both keys are present, `orientation` wins; `hand` alone is read as the
/// older files meant it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawTabletSettings", into = "RawTabletSettings")]
pub struct TabletSettings {
    /// Sync the stored pages as soon as the tablet connects.
    pub auto_sync: bool,
    /// Delete each page from the tablet once its note is written and checked.
    pub delete_after_import: bool,
    /// How the tablet is held (the Slate).
    pub orientation: Orientation,
    /// How the Xiaomi blackboard is held (`board_position`): its own setting, independent of
    /// the Slate's `orientation`.
    pub board_position: BoardPosition,
    /// What the tablet's button does in live mode.
    pub button: LiveButton,
    /// Keys this version does not know about, kept verbatim.
    pub extra: toml::Table,
}

/// The tablet table as stored: the legacy `hand` key next to `orientation`.
#[derive(Serialize, Deserialize)]
struct RawTabletSettings {
    #[serde(default = "yes")]
    auto_sync: bool,
    #[serde(default = "yes")]
    delete_after_import: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    orientation: Option<Orientation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hand: Option<String>,
    /// Read as any value, so that one this version does not know (another word, a number) loads as
    /// the default instead of making the file unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    board_position: Option<toml::Value>,
    #[serde(default)]
    button: LiveButton,
    #[serde(flatten)]
    extra: toml::Table,
}

impl From<RawTabletSettings> for TabletSettings {
    fn from(raw: RawTabletSettings) -> Self {
        Self {
            auto_sync: raw.auto_sync,
            delete_after_import: raw.delete_after_import,
            orientation: raw
                .orientation
                .or_else(|| raw.hand.map(Orientation::from))
                .unwrap_or_default(),
            board_position: raw
                .board_position
                .as_ref()
                .and_then(toml::Value::as_str)
                .and_then(BoardPosition::from_name)
                .unwrap_or_default(),
            button: raw.button,
            extra: raw.extra,
        }
    }
}

impl From<TabletSettings> for RawTabletSettings {
    fn from(settings: TabletSettings) -> Self {
        // An older Ardoise only knows the half turn.
        let hand = if settings.orientation == Orientation::LandscapeFlipped {
            "left"
        } else {
            "right"
        };
        Self {
            auto_sync: settings.auto_sync,
            delete_after_import: settings.delete_after_import,
            orientation: Some(settings.orientation),
            hand: Some(hand.to_owned()),
            board_position: Some(toml::Value::String(
                settings.board_position.name().to_owned(),
            )),
            button: settings.button,
            extra: settings.extra,
        }
    }
}

impl Default for TabletSettings {
    fn default() -> Self {
        Self {
            auto_sync: true,
            delete_after_import: true,
            orientation: Orientation::Landscape,
            board_position: BoardPosition::ButtonsBottom,
            button: LiveButton::NewPage,
            extra: toml::Table::new(),
        }
    }
}

/// Language of the handwriting recognition (SPEC §4.7). Stored as `"auto"`, `"fr"` or `"en"`;
/// any other value (written by a newer version on another PC) loads as
/// [`Unknown`](Self::Unknown), which works as `auto` and is written back verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum HandwritingLanguage {
    /// The interface language when its recognizer is installed on the PC, else the first
    /// installed one (each PC decides with its own recognizers).
    #[default]
    Auto,
    Fr,
    En,
    /// A value this version does not know, kept as written.
    Unknown(String),
}

impl HandwritingLanguage {
    /// The choice for a program that only knows auto / fr / en: `Auto` for an unknown value.
    pub fn known(&self) -> HandwritingLanguage {
        if matches!(self, HandwritingLanguage::Unknown(_)) {
            HandwritingLanguage::Auto
        } else {
            self.clone()
        }
    }
}

impl From<String> for HandwritingLanguage {
    fn from(text: String) -> Self {
        match text.as_str() {
            "auto" => HandwritingLanguage::Auto,
            "fr" => HandwritingLanguage::Fr,
            "en" => HandwritingLanguage::En,
            _ => HandwritingLanguage::Unknown(text),
        }
    }
}

impl From<HandwritingLanguage> for String {
    fn from(language: HandwritingLanguage) -> Self {
        match language {
            HandwritingLanguage::Auto => "auto".to_owned(),
            HandwritingLanguage::Fr => "fr".to_owned(),
            HandwritingLanguage::En => "en".to_owned(),
            HandwritingLanguage::Unknown(text) => text,
        }
    }
}

/// Handwriting recognition (SPEC §4.7), shared by every computer. Its results are a cache on
/// each PC, never in this file nor in the library.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HandwritingSettings {
    #[serde(default)]
    pub language: HandwritingLanguage,
    /// Keys this version does not know about, kept verbatim.
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// Port of the share on the local network when `ardoise.toml` does not choose one.
pub const DEFAULT_SHARE_PORT: u16 = 8765;

/// Sharing the sheet on the local network (SPEC §4.10), shared by every computer. The port is
/// fixed so that the firewall's permission given the first time stays valid. A missing, zero or
/// invalid value loads as [`DEFAULT_SHARE_PORT`] (and is written back as such).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawShareSettings", into = "RawShareSettings")]
pub struct ShareSettings {
    /// TCP port listened on while sharing.
    pub port: u16,
    /// Keys this version does not know about, kept verbatim.
    pub extra: toml::Table,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self {
            port: DEFAULT_SHARE_PORT,
            extra: toml::Table::new(),
        }
    }
}

/// The share table as stored: any value under `port`, so that a typing error in the file does
/// not make the whole file unreadable.
#[derive(Serialize, Deserialize)]
struct RawShareSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<toml::Value>,
    #[serde(flatten)]
    extra: toml::Table,
}

impl From<RawShareSettings> for ShareSettings {
    fn from(raw: RawShareSettings) -> Self {
        let port = raw
            .port
            .and_then(|value| value.as_integer())
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
            .unwrap_or(DEFAULT_SHARE_PORT);
        Self {
            port,
            extra: raw.extra,
        }
    }
}

impl From<ShareSettings> for RawShareSettings {
    fn from(settings: ShareSettings) -> Self {
        Self {
            port: Some(toml::Value::Integer(i64::from(settings.port))),
            extra: settings.extra,
        }
    }
}

/// "Redresser les formes" as the user sets it next to the editor's button (SPEC §4.4,
/// `docs/questions.md` Q12), the same for every note and every computer using this copy. The
/// defaults are the fixed thresholds of before M15 ([`ShapeTuning::default`]). Every value is
/// kept within the limits of [`ShapeTuning`] when read and when set, and a value of a ticked-off
/// box is kept (`snap_angle = false` keeps `snap_angle_deg`) so that ticking it again brings it
/// back. A missing, mistyped or out of range value loads as its default or limit (and is written
/// back as such), so that a typing error in the file does not make the whole file unreadable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawShapeSettings", into = "RawShapeSettings")]
pub struct ShapeSettings {
    /// How far a stroke may stray from its ideal shape: 1 (strict) to 5 (lenient).
    pub tolerance: u8,
    /// Smallest line or arrow, in millimetres (5 to 25).
    pub min_size_mm: f64,
    /// Make what is nearly horizontal or vertical exactly so.
    pub snap_angle: bool,
    /// Up to how many degrees (1 to 10).
    pub snap_angle_deg: f64,
    /// Make a circle or a square of what is nearly round or square.
    pub snap_round: bool,
    /// Within how many percent of round or square (2 to 20).
    pub snap_round_percent: f64,
    /// Keys this version does not know about, kept verbatim.
    pub extra: toml::Table,
}

impl Default for ShapeSettings {
    fn default() -> Self {
        Self::from_tuning(&ShapeTuning::default())
    }
}

impl ShapeSettings {
    /// The settings that give exactly `tuning` (an alignment that is `None` is ticked off and
    /// keeps its default value).
    pub fn from_tuning(tuning: &ShapeTuning) -> Self {
        let default = ShapeTuning::default();
        Self {
            tolerance: tuning.tolerance,
            min_size_mm: tuning.min_size_mm,
            snap_angle: tuning.snap_angle_deg.is_some(),
            snap_angle_deg: tuning
                .snap_angle_deg
                .or(default.snap_angle_deg)
                .unwrap_or(4.0),
            snap_round: tuning.snap_round_percent.is_some(),
            snap_round_percent: tuning
                .snap_round_percent
                .or(default.snap_round_percent)
                .unwrap_or(10.0),
            extra: toml::Table::new(),
        }
    }

    /// The same settings with every value brought within its limits (a value that is not a
    /// number takes its default).
    pub fn clamped(self) -> Self {
        let tuning = ShapeTuning {
            tolerance: self.tolerance,
            min_size_mm: self.min_size_mm,
            snap_angle_deg: Some(self.snap_angle_deg),
            snap_round_percent: Some(self.snap_round_percent),
        }
        .clamped();
        Self {
            tolerance: tuning.tolerance,
            min_size_mm: tuning.min_size_mm,
            snap_angle_deg: tuning.snap_angle_deg.unwrap_or(self.snap_angle_deg),
            snap_round_percent: tuning.snap_round_percent.unwrap_or(self.snap_round_percent),
            ..self
        }
    }

    /// What [`ardoise_ink::straighten_with`] takes: an alignment whose box is ticked off is
    /// `None`. The values are brought within their limits.
    pub fn tuning(&self) -> ShapeTuning {
        ShapeTuning {
            tolerance: self.tolerance,
            min_size_mm: self.min_size_mm,
            snap_angle_deg: self.snap_angle.then_some(self.snap_angle_deg),
            snap_round_percent: self.snap_round.then_some(self.snap_round_percent),
        }
        .clamped()
    }
}

/// The shapes table as stored: any value under each key, so that a typing error in the file
/// does not make the whole file unreadable.
#[derive(Serialize, Deserialize)]
struct RawShapeSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tolerance: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_size_mm: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snap_angle: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snap_angle_deg: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snap_round: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snap_round_percent: Option<toml::Value>,
    #[serde(flatten)]
    extra: toml::Table,
}

/// A finite number stored as an integer or a float; anything else is `None`.
fn finite_number(value: &Option<toml::Value>) -> Option<f64> {
    let number = match value.as_ref()? {
        toml::Value::Integer(i) => *i as f64,
        toml::Value::Float(f) => *f,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

impl From<RawShapeSettings> for ShapeSettings {
    fn from(raw: RawShapeSettings) -> Self {
        let default = ShapeSettings::default();
        let flag = |value: &Option<toml::Value>, fallback: bool| {
            value
                .as_ref()
                .and_then(toml::Value::as_bool)
                .unwrap_or(fallback)
        };
        ShapeSettings {
            tolerance: finite_number(&raw.tolerance)
                .map_or(default.tolerance, |n| n.round().clamp(0.0, 255.0) as u8),
            min_size_mm: finite_number(&raw.min_size_mm).unwrap_or(default.min_size_mm),
            snap_angle: flag(&raw.snap_angle, default.snap_angle),
            snap_angle_deg: finite_number(&raw.snap_angle_deg).unwrap_or(default.snap_angle_deg),
            snap_round: flag(&raw.snap_round, default.snap_round),
            snap_round_percent: finite_number(&raw.snap_round_percent)
                .unwrap_or(default.snap_round_percent),
            extra: raw.extra,
        }
        .clamped()
    }
}

impl From<ShapeSettings> for RawShapeSettings {
    fn from(settings: ShapeSettings) -> Self {
        let settings = settings.clamped();
        Self {
            tolerance: Some(toml::Value::Integer(i64::from(settings.tolerance))),
            min_size_mm: Some(toml::Value::Float(settings.min_size_mm)),
            snap_angle: Some(toml::Value::Boolean(settings.snap_angle)),
            snap_angle_deg: Some(toml::Value::Float(settings.snap_angle_deg)),
            snap_round: Some(toml::Value::Boolean(settings.snap_round)),
            snap_round_percent: Some(toml::Value::Float(settings.snap_round_percent)),
            extra: settings.extra,
        }
    }
}

/// Settings that only make sense on one computer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MachineSettings {
    /// Library folder on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<PathBuf>,
    /// Key of the screen last chosen for the presentation window (`name@x,y`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector: Option<String>,
    /// Microphone chosen for the narration (the stable id of the input device); the system's
    /// default when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<String>,
    /// The user allows the OpenH264 fallback for MP4 on this computer (SPEC §4.5, §6.2: it is
    /// downloaded on request, and can be turned off and removed).
    #[serde(default, skip_serializing_if = "is_false")]
    pub openh264: bool,
    /// Port of the share on the local network on this computer (SPEC §4.10): the first free
    /// one after `[share] port` once that one was taken by another program here. Overrides
    /// `[share] port`, which every computer reads. A zero, out of range or mistyped value
    /// loads as unset.
    #[serde(
        default,
        deserialize_with = "lenient_port",
        skip_serializing_if = "Option::is_none"
    )]
    pub share_port: Option<u16>,
    /// Keys this version does not know about, kept verbatim.
    #[serde(flatten)]
    pub extra: toml::Table,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A TCP port as stored: anything but an integer from 1 to 65535 reads as unset, so that a
/// typing error in the file does not make the whole file unreadable.
fn lenient_port<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u16>, D::Error> {
    let value = Option::<toml::Value>::deserialize(deserializer)?;
    Ok(value
        .and_then(|value| value.as_integer())
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0))
}

/// Contents of `ardoise.toml`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Settings {
    /// Interface language.
    #[serde(default)]
    pub language: Language,
    /// Interface theme.
    #[serde(default)]
    pub theme: Theme,
    /// Automatic export after a sync.
    #[serde(default)]
    pub auto_export: AutoExport,
    /// The tablet's options.
    #[serde(default)]
    pub tablet: TabletSettings,
    /// Handwriting recognition.
    #[serde(default)]
    pub handwriting: HandwritingSettings,
    /// Sharing the sheet on the local network.
    #[serde(default)]
    pub share: ShareSettings,
    /// "Redresser les formes".
    #[serde(default)]
    pub shapes: ShapeSettings,
    /// Per-computer settings, keyed by machine name.
    #[serde(default)]
    pub machines: BTreeMap<String, MachineSettings>,
    /// Keys this version does not know about, kept verbatim.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Settings {
    /// Library folder configured for `machine`, if any.
    pub fn library_for(&self, machine: &str) -> Option<&Path> {
        self.machines.get(machine)?.library.as_deref()
    }

    /// Sets the library folder of `machine`, creating its section if needed.
    pub fn set_library(&mut self, machine: &str, path: PathBuf) {
        self.machines.entry(machine.to_owned()).or_default().library = Some(path);
    }

    /// Microphone chosen on `machine`, if any.
    pub fn microphone_for(&self, machine: &str) -> Option<&str> {
        self.machines.get(machine)?.microphone.as_deref()
    }

    /// Sets the microphone of `machine` (`None`: the system's default). A machine without a
    /// section gets one only for a microphone.
    pub fn set_microphone(&mut self, machine: &str, microphone: Option<String>) {
        match self.machines.get_mut(machine) {
            Some(settings) => settings.microphone = microphone,
            None if microphone.is_some() => {
                self.machines
                    .entry(machine.to_owned())
                    .or_default()
                    .microphone = microphone;
            }
            None => {}
        }
    }

    /// Whether the OpenH264 fallback is allowed on `machine` (not by default).
    pub fn openh264_allowed(&self, machine: &str) -> bool {
        self.machines.get(machine).is_some_and(|m| m.openh264)
    }

    /// Allows or disallows the OpenH264 fallback on `machine`. A machine without a section gets
    /// one only to allow it.
    pub fn set_openh264_allowed(&mut self, machine: &str, allowed: bool) {
        match self.machines.get_mut(machine) {
            Some(settings) => settings.openh264 = allowed,
            None if allowed => {
                self.machines
                    .entry(machine.to_owned())
                    .or_default()
                    .openh264 = true;
            }
            None => {}
        }
    }

    /// Port the share listens on first on `machine`: its own `share_port` if it has one, else
    /// `[share] port` (shared by every computer; 8765 by default).
    pub fn share_port_for(&self, machine: &str) -> u16 {
        self.machine_share_port(machine).unwrap_or(self.share.port)
    }

    /// Port of the share kept for `machine` alone, if any.
    pub fn machine_share_port(&self, machine: &str) -> Option<u16> {
        self.machines.get(machine)?.share_port
    }

    /// Keeps `port` for the share of `machine` (`None`: back to `[share] port`). A machine
    /// without a section gets one only for a port.
    pub fn set_share_port(&mut self, machine: &str, port: Option<u16>) {
        match self.machines.get_mut(machine) {
            Some(settings) => settings.share_port = port,
            None if port.is_some() => {
                self.machines
                    .entry(machine.to_owned())
                    .or_default()
                    .share_port = port;
            }
            None => {}
        }
    }
}

/// Failure while reading or writing the settings file.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// The file or its folder could not be read or written.
    #[error("cannot access settings at {}: {source}", path.display())]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Underlying error.
        source: io::Error,
    },
    /// The file is not valid settings TOML. It is left untouched.
    #[error("cannot parse settings at {}: {message}", path.display())]
    Parse {
        /// Path of the unreadable file.
        path: PathBuf,
        /// Parser diagnostic.
        message: String,
    },
    /// The settings could not be turned into TOML.
    #[error("cannot serialize settings: {0}")]
    Serialize(String),
}

impl SettingsError {
    /// The file that cannot be read or written, when the failure is about one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            SettingsError::Io { path, .. } | SettingsError::Parse { path, .. } => Some(path),
            SettingsError::Serialize(_) => None,
        }
    }
}

/// Handle on the settings of the current computer.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    /// The file next to the executable.
    portable: PathBuf,
    /// The files that may stand in for it under `%APPDATA%`: the usual one, then the one of this
    /// copy of Ardoise alone, for when the first is taken by a copy in another folder.
    stand_ins: [PathBuf; 2],
    machine: String,
}

/// In a file under `%APPDATA%`: the one next to an executable that it stands in for.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StandsInFor {
    /// Where that file is.
    file: String,
    /// What was in it (nothing without a file): what differs from it was changed since, on this
    /// computer.
    content: String,
}

impl StandsInFor {
    /// Its table in the file.
    const KEY: &'static str = "stands_in_for";
}

/// The settings file that counts for this copy on this computer.
struct Counting {
    path: PathBuf,
    /// Its content; `None` when there is no file yet.
    text: Option<String>,
    place: Place,
}

/// Where the settings file that counts is.
enum Place {
    NextToExe,
    /// Under `%APPDATA%`, for the file next to the executable (not said by a file that is
    /// damaged, or still to be made).
    StandIn(Option<StandsInFor>),
    /// Under `%APPDATA%`, of nobody or of a copy in another folder: it serves this one until its
    /// first change, as long as there is no file next to the executable.
    Shared,
}

/// Held while the settings are read, changed and written, so that two changes made at the same
/// time by this process are both kept.
static UPDATING: Mutex<()> = Mutex::new(());

/// How many times a settings file held by another program is tried, and how long apart.
const READ_ATTEMPTS: u32 = 5;
const READ_RETRY_DELAY: Duration = Duration::from_millis(40);

impl SettingsStore {
    /// Name of the settings file.
    pub const FILE_NAME: &'static str = "ardoise.toml";

    /// The settings of the copy of Ardoise in `exe_dir`, for the computer `machine`. The file that
    /// counts is looked up each time they are read or changed. In order:
    ///
    /// 1. the file under `appdata_dir/Ardoise` that stands in for the one of `exe_dir`;
    /// 2. `exe_dir/ardoise.toml`;
    /// 3. `appdata_dir/Ardoise/ardoise.toml`, whichever copy left it there;
    /// 4. without any, the one [`update`](Self::update) will create: next to the executable, or
    ///    under `appdata_dir` when `exe_dir` cannot be written.
    pub fn locate(exe_dir: &Path, appdata_dir: &Path, machine: impl Into<String>) -> SettingsStore {
        let portable = exe_dir.join(Self::FILE_NAME);
        let roaming = appdata_dir.join("Ardoise");
        let copy = settings_hash(&settings_key(&portable));
        SettingsStore {
            stand_ins: [
                roaming.join(Self::FILE_NAME),
                roaming.join(format!("ardoise-{copy}.toml")),
            ],
            portable,
            machine: machine.into(),
        }
    }

    /// Locates the settings for the running app: the folder of the current executable,
    /// `%APPDATA%`, and the computer name.
    pub fn open_default() -> Result<SettingsStore, SettingsError> {
        let exe = std::env::current_exe().map_err(|source| SettingsError::Io {
            path: PathBuf::from("<current executable>"),
            source,
        })?;
        let exe_dir = exe.parent().ok_or_else(|| SettingsError::Io {
            path: exe.clone(),
            source: io::Error::new(io::ErrorKind::NotFound, "executable has no parent folder"),
        })?;
        let appdata = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| SettingsError::Io {
                path: PathBuf::from("%APPDATA%"),
                source: io::Error::new(io::ErrorKind::NotFound, "APPDATA is not set"),
            })?;
        Ok(Self::locate(exe_dir, &appdata, machine_name()))
    }

    /// Path of the settings file that counts now (it may not exist yet, or be damaged).
    pub fn path(&self) -> PathBuf {
        match self.counting() {
            Ok(Counting { text: None, .. }) if !is_writable_dir_of(&self.portable) => {
                self.stand_ins[0].clone()
            }
            Ok(counting) => counting.path,
            Err(error) => error.path().unwrap_or(&self.portable).to_path_buf(),
        }
    }

    /// The settings file next to the executable, whether or not it is the one that counts, and
    /// even when there is none: it names this copy of Ardoise ([`settings_key`]), always the same
    /// for every process of the copy.
    pub fn copy(&self) -> &Path {
        &self.portable
    }

    /// Name of the current computer, the key of its `[machines]` section.
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// Finds the file that counts (see [`locate`](Self::locate)).
    fn counting(&self) -> Result<Counting, SettingsError> {
        let [usual, own] = &self.stand_ins;
        let mut shared = None;
        for path in [usual, own] {
            let Some(text) = read_stand_in(path)? else {
                continue;
            };
            let stands_in = self.stands_in(&text);
            if stands_in.is_some() || path == own || self.is_named_in(&text) {
                return Ok(Counting {
                    path: path.clone(),
                    text: Some(text),
                    place: Place::StandIn(stands_in),
                });
            }
            shared = Some(text);
        }
        // After the others: a stand-in goes only once this one has what it said. A failure to read
        // it is not the same as no file, which a change would replace.
        let text = read_text(&self.portable)?;
        Ok(match (text, shared) {
            (None, Some(text)) => Counting {
                path: usual.clone(),
                text: Some(text),
                place: Place::Shared,
            },
            (text, _) => Counting {
                path: self.portable.clone(),
                text,
                place: Place::NextToExe,
            },
        })
    }

    /// Whether `stands_in` was left by the copy in this very folder.
    fn is_here(&self, stands_in: &StandsInFor) -> bool {
        settings_key_of(&stands_in.file) == settings_key(&self.portable)
    }

    /// Whether the file next to the executable can be written, as far as a trial tells. The
    /// ordinary change does not ask: it writes.
    fn is_writable(&self) -> bool {
        !is_read_only(&self.portable) && is_writable_dir_of(&self.portable)
    }

    /// What `text`, a file under `%APPDATA%`, says when it stands in for the file next to this
    /// executable. That one may have moved since (a stick under another letter, a folder moved):
    /// it is then no longer where it was, and has the same content here.
    fn stands_in(&self, text: &str) -> Option<StandsInFor> {
        let stands_in = StandsInFor::read(text)?;
        let has_moved = || {
            !stands_in.content.is_empty()
                && fs::read_to_string(&self.portable).is_ok_and(|text| text == stands_in.content)
                && !Path::new(&stands_in.file).exists()
        };
        (self.is_here(&stands_in) || has_moved()).then_some(stands_in)
    }

    /// Whether `text`, a file under `%APPDATA%` that cannot be parsed, names the file next to this
    /// executable (as TOML writes a path, with its `\` doubled or not).
    fn is_named_in(&self, text: &str) -> bool {
        if toml::from_str::<toml::Table>(text).is_ok() {
            return false;
        }
        let flat = |text: &str| settings_key_of(text).replace(r"\\", r"\");
        flat(text).contains(&flat(&settings_key(&self.portable)))
    }

    /// Reads the settings, the defaults while there is no file. An invalid file is a
    /// [`SettingsError::Parse`] and is never overwritten.
    pub fn load(&self) -> Result<Settings, SettingsError> {
        self.counting()?.settings()
    }

    /// Applies `f` to the settings and saves them atomically, returning the new value.
    ///
    /// The file is re-read first, so sections written meanwhile by another PC (through
    /// Nextcloud) are kept, and one change is made at a time: `f` must not change the settings
    /// itself. They are saved next to the executable when that is possible, with what was
    /// changed under `%APPDATA%` while it was not; else under `%APPDATA%`. The parent folder is
    /// created if needed.
    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> Result<Settings, SettingsError> {
        let _updating = UPDATING.lock().unwrap_or_else(PoisonError::into_inner);
        let counting = self.counting()?;
        let mut settings = counting.settings()?;
        let before = match counting.place {
            place @ (Place::NextToExe | Place::Shared) => {
                f(&mut settings);
                // Written first, asked after: a passing failure is one, not another place to be.
                if !is_read_only(&self.portable) {
                    match self.write(&self.portable, &settings, None) {
                        Ok(_) => return Ok(settings),
                        Err(error) if is_writable_dir_of(&self.portable) => return Err(error),
                        Err(_) => {}
                    }
                }
                let [usual, own] = &self.stand_ins;
                let (free, content) = match (place, counting.text.unwrap_or_default()) {
                    // Of nobody: it becomes this copy's.
                    (Place::Shared, text) => (StandsInFor::read(&text).is_none(), String::new()),
                    // Something under the usual name is of another copy, or of another time.
                    (_, text) => (!usual.exists(), text),
                };
                let path = if free { usual } else { own };
                self.write(path, &settings, Some(self.stand_in_for(content)))?;
                return Ok(settings);
            }
            Place::StandIn(before) => before,
        };
        let has_moved = before.as_ref().is_some_and(|before| !self.is_here(before));
        let started_from = before.map(|before| before.content).unwrap_or_default();
        let joined = if self.is_writable() {
            self.joined(&settings, &started_from)
        } else {
            None
        };
        let Some((mut joined, theirs)) = joined else {
            f(&mut settings);
            // Named again, in case the folder moved; what it started from stays.
            let stands_in = self.stand_in_for(started_from);
            self.write(&counting.path, &settings, Some(stands_in))?;
            return Ok(settings);
        };
        f(&mut joined);
        if has_moved {
            // The folder it was left for may only be out of reach (a share, a stick) and this one
            // be a copy of it: it stays for that one, and says nothing here once this is written.
            self.write(&self.portable, &joined, None)?;
            return Ok(joined);
        }
        // First where it counts until the end: whatever fails after, the change is saved.
        self.write(&counting.path, &joined, Some(self.stand_in_for(theirs)))?;
        if let Ok(text) = self.write(&self.portable, &joined, None)
            && put_away(&counting.path).is_err()
        {
            let _ = self.write(&counting.path, &joined, Some(self.stand_in_for(text)));
        }
        Ok(joined)
    }

    /// Joins what was changed under `%APPDATA%` to the file next to the executable, if that one
    /// can be written again. For the app when it starts: until then the settings are right on this
    /// computer, but the others that share the file do not have them, nor this one theirs.
    pub fn settle(&self) -> Result<(), SettingsError> {
        let counting = self.counting()?;
        if matches!(counting.place, Place::StandIn(Some(_))) && self.is_writable() {
            self.update(|_| {})?;
        }
        Ok(())
    }

    /// What a file with the settings `content` next to the executable gets as its stand-in.
    fn stand_in_for(&self, content: String) -> StandsInFor {
        StandsInFor {
            file: plain(&resolved(&self.portable).to_string_lossy()),
            content,
        }
    }

    /// The settings of the file next to the executable with what `mine` changed in its stand-in
    /// since that one started from `started_from`, and the text of the file; `None` when it cannot
    /// be read.
    fn joined(&self, mine: &Settings, started_from: &str) -> Option<(Settings, String)> {
        let Some(text) = read_text(&self.portable).ok()? else {
            return Some((mine.clone(), String::new()));
        };
        let theirs = parse(&self.portable, &text).ok()?;
        let base = parse(&self.portable, started_from).unwrap_or_default();
        let table = |settings: &Settings| toml::Table::try_from(settings).ok();
        let joined = joined_tables(table(mine)?, &table(&base)?, table(&theirs)?);
        Some((joined.try_into().ok()?, text))
    }

    /// Writes `settings` to `path`; returns what was written.
    fn write(
        &self,
        path: &Path,
        settings: &Settings,
        stands_in: Option<StandsInFor>,
    ) -> Result<String, SettingsError> {
        let serialize_err = |e: toml::ser::Error| SettingsError::Serialize(e.to_string());
        // Going through `toml::Table` puts plain values before sub-tables, whatever the
        // order of the flattened fields.
        let mut table = toml::Table::try_from(settings).map_err(serialize_err)?;
        if let Some(stands_in) = stands_in {
            let stands_in = toml::Value::try_from(stands_in).map_err(serialize_err)?;
            table.insert(StandsInFor::KEY.to_owned(), stands_in);
        }
        let text = toml::to_string_pretty(&table).map_err(serialize_err)?;
        let io_err = |source| SettingsError::Io {
            path: path.to_path_buf(),
            source,
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        write_atomic(path, text.as_bytes()).map_err(io_err)?;
        Ok(text)
    }
}

impl StandsInFor {
    /// Its table in the file `text`, if it has one.
    fn read(text: &str) -> Option<StandsInFor> {
        #[derive(Deserialize)]
        struct File {
            stands_in_for: Option<StandsInFor>,
        }
        toml::from_str::<File>(text).ok()?.stands_in_for
    }
}

impl Counting {
    fn settings(&self) -> Result<Settings, SettingsError> {
        match &self.text {
            Some(text) => parse(&self.path, text),
            None => Ok(Settings::default()),
        }
    }
}

/// `theirs` with what differs between `base` and `mine`, table by table.
fn joined_tables(mine: toml::Table, base: &toml::Table, theirs: toml::Table) -> toml::Table {
    let mut joined = theirs;
    for key in base.keys() {
        if !mine.contains_key(key) {
            joined.remove(key);
        }
    }
    for (key, value) in mine {
        let before = base.get(&key);
        if before == Some(&value) {
            continue;
        }
        let value = match (value, joined.remove(&key)) {
            (toml::Value::Table(mine), Some(toml::Value::Table(theirs))) => {
                let empty = toml::Table::new();
                let before = before.and_then(toml::Value::as_table).unwrap_or(&empty);
                toml::Value::Table(joined_tables(mine, before, theirs))
            }
            (value, _) => value,
        };
        joined.insert(key, value);
    }
    joined
}

/// Renames a file that stood in for the one next to the executable to `<name>-old.toml`, which is
/// never read (the one before is replaced).
fn put_away(path: &Path) -> io::Result<()> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    match rename_with_retry(path, &path.with_file_name(format!("{name}-old.toml"))) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The settings `text` of the file at `path`.
fn parse(path: &Path, text: &str) -> Result<Settings, SettingsError> {
    let mut settings: Settings = toml::from_str(text).map_err(|e| SettingsError::Parse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    // About the file, not a setting.
    settings.extra.remove(StandsInFor::KEY);
    Ok(settings)
}

/// The text of the file at `path`, `None` when there is none. A sync client or an antivirus may
/// hold the file for a moment: it is then tried again.
fn read_text(path: &Path) -> Result<Option<String>, SettingsError> {
    let io_err = |source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    };
    match read_bytes(path).map_err(io_err)? {
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(text)),
            Err(error) => Err(io_err(io::Error::new(io::ErrorKind::InvalidData, error))),
        },
        None => Ok(None),
    }
}

/// The text of a file under `%APPDATA%`, which most copies never use: one that is not text, or a
/// folder out of reach, must not stop them. A file that is there but held is an error: it may be
/// the one that counts.
fn read_stand_in(path: &Path) -> Result<Option<String>, SettingsError> {
    match read_bytes(path) {
        Ok(bytes) => Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())),
        Err(source) if is_held(&source) => Err(SettingsError::Io {
            path: path.to_path_buf(),
            source,
        }),
        Err(_) => Ok(None),
    }
}

/// What is in the file at `path`, tried again while another program holds it.
fn read_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut attempt = 1;
    loop {
        match fs::read(path) {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(e) if attempt < READ_ATTEMPTS && is_held(&e) => {
                attempt += 1;
                std::thread::sleep(READ_RETRY_DELAY);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Windows' errors for a file another program holds: access denied, sharing violation, lock
/// violation.
fn is_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Whether the file at `path` has the read-only attribute (it could not be replaced).
fn is_read_only(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly())
}

/// Probes whether files can be created in the folder of `path` by creating and deleting a
/// temporary one, under a new name each time: one left behind says nothing.
fn is_writable_dir_of(path: &Path) -> bool {
    static PROBES: AtomicU32 = AtomicU32::new(0);
    let Some(dir) = path.parent() else {
        return false;
    };
    (0..3).any(|_| {
        let probe = dir.join(format!(
            ".ardoise-write-test-{}-{}.part",
            std::process::id(),
            PROBES.fetch_add(1, Ordering::Relaxed)
        ));
        let made = OpenOptions::new().write(true).create_new(true).open(&probe);
        let made = made.map(drop).is_ok();
        if made {
            let _ = remove_file_with_retry(&probe);
        }
        made
    })
}

/// FNV-1a, 64 bits: a hash that never changes between builds (unlike `DefaultHasher`).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The settings location as compared between copies: `\\?\` dropped, `/` as `\`, lower case
/// (Windows paths ignore case).
pub fn settings_key_of(path: &str) -> String {
    plain(path).replace('/', "\\").to_lowercase()
}

/// `path` without the `\\?\` that the file system puts before the paths it gives.
fn plain(path: &str) -> String {
    path.strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .unwrap_or_else(|| path.strip_prefix(r"\\?\").unwrap_or(path).to_owned())
}

/// 8 hex digits naming the copy of Ardoise whose settings are at `settings_key`
/// ([`settings_key`]): in the name of the assistant's pipe, and of the per-PC files of that copy.
pub fn settings_hash(settings_key: &str) -> String {
    let hash = fnv1a64(settings_key.as_bytes());
    // The two halves folded: 8 hex digits are plenty for the few copies of one user.
    let short = (hash ^ (hash >> 32)) as u32;
    format!("{short:08x}")
}

/// The settings file as a stable key: its folder resolved by the file system (true case, long
/// names, links followed) when it exists, then [`settings_key_of`].
pub fn settings_key(settings: &Path) -> String {
    settings_key_of(&resolved(settings).to_string_lossy())
}

/// `file` with its folder resolved by the file system when that one exists.
fn resolved(file: &Path) -> PathBuf {
    match (file.parent(), file.file_name()) {
        (Some(dir), Some(name)) => fs::canonicalize(dir)
            .map(|dir| dir.join(name))
            .unwrap_or_else(|_| file.to_path_buf()),
        _ => file.to_path_buf(),
    }
}

/// Name of this computer: `%COMPUTERNAME%` on Windows, else `HOSTNAME`, else `"unknown"`.
pub fn machine_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &Path) -> SettingsStore {
        SettingsStore::locate(dir, dir, "PC-A")
    }

    #[test]
    fn missing_file_yields_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        assert_eq!(store.load().unwrap(), Settings::default());
        assert!(!store.path().exists(), "load must not create the file");
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let saved = store
            .update(|s| {
                s.language = Language::Fr;
                s.theme = Theme::Dark;
                s.set_library("PC-A", PathBuf::from(r"C:\Users\prof\Nextcloud\Ardoise"));
                s.set_library("PC-B", PathBuf::from(r"D:\Nextcloud\Ardoise"));
            })
            .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded, saved);
        assert_eq!(loaded.language, Language::Fr);
        assert_eq!(loaded.theme, Theme::Dark);
        assert_eq!(
            loaded.library_for("PC-B"),
            Some(Path::new(r"D:\Nextcloud\Ardoise"))
        );
    }

    #[test]
    fn parses_documented_format() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "language = \"auto\"\ntheme = \"system\"\n\n[machines.\"PC-MAISON\"]\nlibrary = 'C:\\Users\\prof\\Nextcloud\\Ardoise'\n",
        )
        .unwrap();
        let settings = store.load().unwrap();
        assert_eq!(settings.language, Language::Auto);
        assert_eq!(
            settings.library_for("PC-MAISON"),
            Some(Path::new(r"C:\Users\prof\Nextcloud\Ardoise"))
        );
        assert_eq!(settings.library_for("PC-BOULOT"), None);
    }

    #[test]
    fn partial_file_uses_defaults_for_missing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(store.path(), "theme = \"light\"\n").unwrap();
        let settings = store.load().unwrap();
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.language, Language::Auto);
        assert!(settings.machines.is_empty());
    }

    #[test]
    fn unknown_keys_survive_update() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "future_flag = true\n\n[future_section]\nanswer = 42\n\n[machines.\"PC-A\"]\nlibrary = 'C:\\Lib'\nmonitor = 2\n\n[machines.\"PC-A\".pen]\nsmoothing = 0.5\n",
        )
        .unwrap();

        let updated = store
            .update(|s| {
                s.theme = Theme::Dark;
                s.set_library("PC-A", PathBuf::from(r"E:\Lib"));
            })
            .unwrap();
        assert_eq!(updated.theme, Theme::Dark);

        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.extra["future_flag"], toml::Value::Boolean(true));
        assert_eq!(
            reloaded.extra["future_section"]["answer"].as_integer(),
            Some(42)
        );
        let machine = &reloaded.machines["PC-A"];
        assert_eq!(machine.library.as_deref(), Some(Path::new(r"E:\Lib")));
        assert_eq!(machine.extra["monitor"].as_integer(), Some(2));
        assert_eq!(machine.extra["pen"]["smoothing"].as_float(), Some(0.5));
    }

    #[test]
    fn update_keeps_section_written_by_another_pc_after_load() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store
            .update(|s| s.set_library("PC-A", PathBuf::from(r"C:\A")))
            .unwrap();
        let stale = store.load().unwrap();
        assert_eq!(stale.machines.len(), 1);

        // Another PC writes its section and Nextcloud syncs it down.
        let other = SettingsStore::locate(dir.path(), dir.path(), "PC-B");
        other
            .update(|s| s.set_library("PC-B", PathBuf::from(r"D:\B")))
            .unwrap();

        let result = store.update(|s| s.theme = Theme::Light).unwrap();
        assert_eq!(result.library_for("PC-A"), Some(Path::new(r"C:\A")));
        assert_eq!(result.library_for("PC-B"), Some(Path::new(r"D:\B")));
        assert_eq!(store.load().unwrap(), result);
    }

    #[test]
    fn invalid_toml_is_a_parse_error_and_file_is_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let garbage = "language = [this is not toml";
        fs::write(store.path(), garbage).unwrap();

        assert!(matches!(
            store.load(),
            Err(SettingsError::Parse { ref path, .. }) if *path == store.path()
        ));
        assert!(matches!(
            store.update(|s| s.theme = Theme::Dark),
            Err(SettingsError::Parse { .. })
        ));
        assert_eq!(fs::read_to_string(store.path()).unwrap(), garbage);
    }

    #[test]
    fn wrong_value_type_is_a_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(store.path(), "language = \"klingon\"\n").unwrap();
        assert!(matches!(store.load(), Err(SettingsError::Parse { .. })));
    }

    #[test]
    fn update_creates_missing_parent_folder() {
        let dir = tempfile::tempdir().unwrap();
        let appdata = dir.path().join("Roaming");
        let blocked = dir.path().join("file");
        fs::write(&blocked, b"").unwrap();
        // exe_dir is not writable, so the file goes under appdata/Ardoise, which does not exist.
        let store = SettingsStore::locate(&blocked.join("exe"), &appdata, "PC-A");
        store.update(|s| s.language = Language::En).unwrap();
        assert!(appdata.join("Ardoise").join("ardoise.toml").is_file());
    }

    #[test]
    fn locate_prefers_existing_file_next_to_exe() {
        let exe = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        fs::write(exe.path().join("ardoise.toml"), "").unwrap();
        fs::create_dir(appdata.path().join("Ardoise")).unwrap();
        fs::write(appdata.path().join("Ardoise").join("ardoise.toml"), "").unwrap();
        let store = SettingsStore::locate(exe.path(), appdata.path(), "PC-A");
        assert_eq!(store.path(), exe.path().join("ardoise.toml"));
        assert_eq!(store.machine(), "PC-A");
    }

    #[test]
    fn locate_uses_existing_appdata_file_when_none_next_to_exe() {
        let exe = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        fs::create_dir(appdata.path().join("Ardoise")).unwrap();
        fs::write(appdata.path().join("Ardoise").join("ardoise.toml"), "").unwrap();
        // The exe folder is writable, but an existing roaming file still wins.
        let store = SettingsStore::locate(exe.path(), appdata.path(), "PC-A");
        assert_eq!(
            store.path(),
            appdata.path().join("Ardoise").join("ardoise.toml")
        );
    }

    #[test]
    fn locate_uses_writable_exe_dir_when_no_file_exists() {
        let exe = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        let store = SettingsStore::locate(exe.path(), appdata.path(), "PC-A");
        assert_eq!(store.path(), exe.path().join("ardoise.toml"));
        // The writability probe leaves nothing behind.
        assert_eq!(fs::read_dir(exe.path()).unwrap().count(), 0);
    }

    #[test]
    fn locate_falls_back_to_appdata_when_exe_dir_not_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let appdata = tmp.path().join("appdata");
        let blocker = tmp.path().join("blocker");
        fs::write(&blocker, b"not a directory").unwrap();
        let exe = blocker.join("bin");
        let store = SettingsStore::locate(&exe, &appdata, "PC-A");
        assert_eq!(store.path(), appdata.join("Ardoise").join("ardoise.toml"));
    }

    /// A folder with a settings file next to the exe and one under `%APPDATA%`, both optional.
    struct Places {
        tmp: tempfile::TempDir,
        exe: PathBuf,
        appdata: PathBuf,
    }

    impl Places {
        fn new(portable: Option<&str>, roaming: Option<&str>) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let places = Places {
                exe: tmp.path().join("exe"),
                appdata: tmp.path().join("appdata"),
                tmp,
            };
            for (dir, text) in [
                (places.exe.clone(), portable),
                (places.appdata.join("Ardoise"), roaming),
            ] {
                fs::create_dir_all(&dir).unwrap();
                if let Some(text) = text {
                    fs::write(dir.join("ardoise.toml"), text).unwrap();
                }
            }
            places
        }

        fn store(&self, machine: &str) -> SettingsStore {
            SettingsStore::locate(&self.exe, &self.appdata, machine)
        }

        fn portable(&self) -> PathBuf {
            self.exe.join("ardoise.toml")
        }

        fn roaming(&self) -> PathBuf {
            self.appdata.join("Ardoise").join("ardoise.toml")
        }

        fn write_protect(&self, on: bool) {
            let mut permissions = fs::metadata(self.portable()).unwrap().permissions();
            permissions.set_readonly(on);
            fs::set_permissions(self.portable(), permissions).unwrap();
        }
    }

    const PORTABLE: &str = "language = \"fr\"\nfuture = 1\n\n[machines.PC-A]\nlibrary = 'C:\\A'\n";

    /// Settings on a write-protected stick or share: they are read there, and saved on this PC.
    #[test]
    fn settings_that_cannot_be_written_next_to_the_exe_go_on_under_appdata() {
        let places = Places::new(Some(PORTABLE), None);
        places.write_protect(true);
        let store = places.store("PC-B");
        assert_eq!(store.path(), places.portable(), "nothing is changed yet");
        let loaded = store.load().unwrap();
        assert_eq!(loaded.language, Language::Fr);
        assert_eq!(loaded.library_for("PC-A"), Some(Path::new(r"C:\A")));
        assert!(!places.roaming().exists(), "load must not create the file");

        store
            .update(|s| s.set_library("PC-B", PathBuf::from(r"D:\B")))
            .unwrap();
        assert_eq!(store.path(), places.roaming());
        assert_eq!(fs::read_to_string(places.portable()).unwrap(), PORTABLE);
        let next = places.store("PC-B").load().unwrap();
        assert_eq!(next.language, Language::Fr);
        assert_eq!(next.library_for("PC-B"), Some(Path::new(r"D:\B")));
        assert_eq!(next.extra["future"].as_integer(), Some(1));

        // The protection is lifted: what was changed joins the file next to the exe.
        places.write_protect(false);
        let store = places.store("PC-B");
        let saved = store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(store.path(), places.portable());
        assert_eq!(saved.library_for("PC-A"), Some(Path::new(r"C:\A")));
        assert_eq!(saved.library_for("PC-B"), Some(Path::new(r"D:\B")));
        assert_eq!(saved.extra["future"].as_integer(), Some(1));
        assert_eq!(store.load().unwrap(), saved);
    }

    /// The same with a folder where no file can be made (`icacls` takes the right away).
    #[cfg(windows)]
    #[test]
    fn a_program_folder_without_write_access_does_not_keep_the_settings() {
        let places = Places::new(Some(PORTABLE), None);
        let icacls = |args: [&str; 2]| {
            let status = std::process::Command::new("icacls")
                .arg(&places.exe)
                .args(args)
                .output()
                .unwrap()
                .status;
            assert!(status.success());
        };
        // Everyone may no longer add files.
        icacls(["/deny", "*S-1-1-0:(WD)"]);
        let store = places.store("PC-A");
        let saved = store.update(|s| s.theme = Theme::Dark);
        icacls(["/remove:d", "*S-1-1-0"]);
        assert_eq!(store.path(), places.roaming());
        let saved = saved.unwrap();
        assert_eq!(saved.library_for("PC-A"), Some(Path::new(r"C:\A")));
        assert_eq!(fs::read_to_string(places.portable()).unwrap(), PORTABLE);
    }

    /// A program folder write-protected for a while, then not, then again: what was last chosen on
    /// this computer counts every time, wherever it was written.
    #[test]
    fn the_last_choice_on_this_pc_wins_in_every_sequence() {
        let places = Places::new(Some(PORTABLE), None);
        // Each time as after a new start.
        let now = || {
            let settings = places.store("PC-A").load().unwrap();
            let library = settings.library_for("PC-A").unwrap().to_path_buf();
            (library, settings.theme)
        };
        let choose = |folder: &str, theme: Theme| {
            let change = |s: &mut Settings| {
                s.set_library("PC-A", PathBuf::from(folder));
                s.theme = theme;
            };
            places.store("PC-A").update(change).unwrap();
        };
        let expected = |folder: &str, theme: Theme| (PathBuf::from(folder), theme);

        places.write_protect(true);
        choose(r"D:\B", Theme::Dark);
        assert_eq!(now(), expected(r"D:\B", Theme::Dark));
        places.write_protect(false);
        assert_eq!(now(), expected(r"D:\B", Theme::Dark), "writable again");
        choose(r"E:\C", Theme::Light);
        assert_eq!(now(), expected(r"E:\C", Theme::Light));
        places.write_protect(true);
        assert_eq!(now(), expected(r"E:\C", Theme::Light), "protected again");
        choose(r"F:\D", Theme::System);
        assert_eq!(now(), expected(r"F:\D", Theme::System));
        places.write_protect(false);
        choose(r"F:\D", Theme::System);
        let text = fs::read_to_string(places.portable()).unwrap();
        assert!(text.contains(r"F:\D") && text.contains("future"), "{text}");
        assert!(
            !places.roaming().exists(),
            "no second file is left to be read"
        );
    }

    /// A file under `%APPDATA%` that is not what this copy left there says nothing: one written
    /// before the file next to the exe came, or the one of a copy in another folder.
    #[test]
    fn the_settings_of_another_time_or_copy_are_not_read() {
        let old = "theme = \"dark\"\n\n[machines.PC-A]\nlibrary = 'D:\\Old'\n";
        for protected in [false, true] {
            let places = Places::new(Some(PORTABLE), Some(old));
            places.write_protect(protected);
            let store = places.store("PC-A");
            let loaded = store.load().unwrap();
            let saved = store.update(|s| s.language = Language::En).unwrap();
            let next = places.store("PC-A").load().unwrap();
            places.write_protect(false);
            assert_eq!(loaded.library_for("PC-A"), Some(Path::new(r"C:\A")));
            assert_eq!(loaded.theme, Theme::System);
            assert_eq!((next.language, &next), (Language::En, &saved));
            assert_eq!(fs::read_to_string(places.roaming()).unwrap(), old);
        }
        // Nor does it get in the way when it is damaged.
        let places = Places::new(Some(PORTABLE), Some("[broken"));
        let loaded = places.store("PC-B").load().unwrap();
        assert_eq!(loaded.language, Language::Fr);
        assert!(places.tmp.path().exists());
    }

    /// The file next to the exe is shared (Nextcloud): another PC goes on changing it while this
    /// one cannot.
    #[test]
    fn two_pcs_keep_what_each_one_changed() {
        let places = Places::new(Some(PORTABLE), None);
        places.write_protect(true);
        let change = |s: &mut Settings| {
            s.theme = Theme::Dark;
            s.set_library("PC-A", PathBuf::from(r"D:\B"));
        };
        places.store("PC-A").update(change).unwrap();
        // The other PC has its own %APPDATA%, and the last word on the file's date.
        places.write_protect(false);
        let other = tempfile::tempdir().unwrap();
        let change = |s: &mut Settings| {
            s.language = Language::En;
            s.set_library("PC-B", PathBuf::from(r"C:\Other"));
        };
        let store = SettingsStore::locate(&places.exe, other.path(), "PC-B");
        store.update(change).unwrap();

        let saved = places.store("PC-A").update(|_| {}).unwrap();
        assert_eq!((saved.theme, saved.language), (Theme::Dark, Language::En));
        assert_eq!(saved.library_for("PC-A"), Some(Path::new(r"D:\B")));
        assert_eq!(saved.library_for("PC-B"), Some(Path::new(r"C:\Other")));
        assert_eq!(store.load().unwrap(), saved);
    }

    /// The app and the assistant's server (`--mcp`), each started at its own time, always work
    /// with the same file.
    #[test]
    fn two_processes_agree_on_the_settings() {
        let places = Places::new(Some(PORTABLE), None);
        let first = places.store("PC-A");
        places.write_protect(true);
        let second = places.store("PC-A");
        let agree = |step: &str| {
            let third = places.store("PC-A");
            for store in [&first, &second] {
                assert_eq!(store.path(), third.path(), "{step}");
                assert_eq!(store.load().unwrap(), third.load().unwrap(), "{step}");
            }
            third
                .load()
                .unwrap()
                .library_for("PC-A")
                .map(Path::to_path_buf)
        };
        let choose = |store: &SettingsStore, folder: &str| {
            store
                .update(|s| s.set_library("PC-A", PathBuf::from(folder)))
                .unwrap();
        };
        assert_eq!(agree("protected"), Some(PathBuf::from(r"C:\A")));
        choose(&first, r"D:\B");
        assert_eq!(
            agree("changed under %APPDATA%"),
            Some(PathBuf::from(r"D:\B"))
        );
        places.write_protect(false);
        assert_eq!(agree("writable again"), Some(PathBuf::from(r"D:\B")));
        choose(&second, r"E:\C");
        assert_eq!(
            agree("changed next to the exe"),
            Some(PathBuf::from(r"E:\C"))
        );
        places.write_protect(true);
        assert_eq!(agree("protected again"), Some(PathBuf::from(r"E:\C")));
        places.write_protect(false);
    }

    /// Settings left under `%APPDATA%` with none next to the executable: every copy starts from
    /// them, and its first change is its own.
    #[test]
    fn settings_without_a_copy_serve_each_one_until_it_changes_something() {
        let places = Places::new(None, Some(PORTABLE));
        let other = places.tmp.path().join("other");
        fs::create_dir(&other).unwrap();
        let other = SettingsStore::locate(&other, &places.appdata, "PC-A");
        let store = places.store("PC-A");
        store.settle().unwrap();
        assert_eq!(store.path(), places.roaming(), "nothing is changed yet");
        let saved = store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(store.path(), places.portable());
        assert_eq!(saved.library_for("PC-A"), Some(Path::new(r"C:\A")));
        let loaded = other.load().unwrap();
        assert_eq!(loaded.library_for("PC-A"), Some(Path::new(r"C:\A")));
        assert_eq!(loaded.theme, Theme::System);

        // Two copies that can write nothing next to them.
        let places = Places::new(None, Some(PORTABLE));
        let blocked = |name: &str| {
            let blocker = places.tmp.path().join(name);
            fs::write(&blocker, "").unwrap();
            SettingsStore::locate(&blocker.join("exe"), &places.appdata, "PC-A")
        };
        let (one, two) = (blocked("one"), blocked("two"));
        one.update(|s| s.theme = Theme::Dark).unwrap();
        two.update(|s| s.theme = Theme::Light).unwrap();
        assert_eq!(one.load().unwrap().theme, Theme::Dark);
        assert_eq!(two.load().unwrap().theme, Theme::Light);
        assert_eq!(one.path(), places.roaming());
        assert_ne!(two.path(), places.roaming());
    }

    /// The ordinary copy, with its settings next to it: a start writes nothing, a change only that
    /// file, and nothing is made under `%APPDATA%`.
    #[test]
    fn an_ordinary_copy_uses_only_the_file_next_to_it() {
        let places = Places::new(Some(PORTABLE), None);
        let names = || {
            let mut names: Vec<_> = fs::read_dir(&places.exe)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let store = places.store("PC-A");
        let modified = || fs::metadata(places.portable()).unwrap().modified().unwrap();
        let before = modified();
        store.settle().unwrap();
        store.load().unwrap();
        assert_eq!(fs::read_to_string(places.portable()).unwrap(), PORTABLE);
        assert_eq!(modified(), before);
        // Probes an earlier run left behind, under whatever name, change nothing.
        for n in 0..5 {
            let left = format!(".ardoise-write-test-{}-{n}.part", std::process::id());
            fs::write(places.exe.join(left), "").unwrap();
        }
        let left = names();
        store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(store.path(), places.portable());
        assert_eq!(names(), left);
        assert_eq!(
            fs::read_dir(places.appdata.join("Ardoise"))
                .unwrap()
                .count(),
            0
        );
    }

    /// The pipe, the single instance, the drafts and the last live session take their names from
    /// it: another value would lose those of the version before.
    #[test]
    fn the_name_of_a_copy_never_changes() {
        assert_eq!(
            settings_key_of(r"C:\Ardoise\ardoise.toml"),
            r"c:\ardoise\ardoise.toml"
        );
        assert_eq!(settings_hash(r"c:\ardoise\ardoise.toml"), "08558eec");
    }

    /// A file under `%APPDATA%` that is no text, or cannot be read: the settings next to the exe
    /// are not concerned.
    #[test]
    fn what_cannot_be_read_under_appdata_does_not_stop_the_copy() {
        let places = Places::new(Some(PORTABLE), None);
        fs::write(places.roaming(), b"theme = \"\xe9t\xe9\"").unwrap();
        let store = places.store("PC-A");
        assert_eq!(store.load().unwrap().language, Language::Fr);
        store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(store.path(), places.portable());
        // The other way round: a file next to the exe that is no text is an error, never replaced.
        fs::write(places.portable(), b"theme = \"\xe9t\xe9\"").unwrap();
        assert!(store.load().is_err());
        assert!(store.update(|s| s.theme = Theme::Light).is_err());
        assert_eq!(
            fs::read(places.portable()).unwrap(),
            b"theme = \"\xe9t\xe9\""
        );
    }

    /// A copy made of a program folder that is only out of reach: what was chosen there comes with
    /// it, and stays for the folder that comes back.
    #[test]
    fn a_copy_leaves_the_settings_of_the_folder_it_was_made_from() {
        let mut places = Places::new(Some(PORTABLE), None);
        places.write_protect(true);
        let change = |s: &mut Settings| s.set_library("PC-A", PathBuf::from(r"D:\B"));
        places.store("PC-A").update(change).unwrap();
        let (share, away) = (places.exe.clone(), places.tmp.path().join("away"));
        let copy = places.tmp.path().join("copy");
        fs::create_dir(&copy).unwrap();
        fs::write(copy.join("ardoise.toml"), PORTABLE).unwrap();
        fs::rename(&share, &away).unwrap();

        places.exe = copy;
        let store = places.store("PC-A");
        store.settle().unwrap();
        assert_eq!(store.path(), places.portable());
        let change = |s: &mut Settings| s.set_library("PC-A", PathBuf::from(r"E:\C"));
        store.update(change).unwrap();
        assert_eq!(store.path(), places.portable());

        fs::rename(&away, &share).unwrap();
        places.exe = share;
        let loaded = places.store("PC-A").load().unwrap();
        places.write_protect(false);
        assert_eq!(loaded.library_for("PC-A"), Some(Path::new(r"D:\B")));
    }

    /// The app, when it starts, gives the other PCs what was chosen on this one meanwhile.
    #[test]
    fn a_start_joins_what_was_changed_under_appdata() {
        let places = Places::new(Some(PORTABLE), None);
        let store = places.store("PC-A");
        places.write_protect(true);
        store.update(|s| s.theme = Theme::Dark).unwrap();
        store.settle().unwrap();
        assert_eq!(store.path(), places.roaming(), "not yet possible");
        places.write_protect(false);
        let before = store.load().unwrap();
        store.settle().unwrap();
        assert_eq!(store.path(), places.portable());
        assert_eq!(store.load().unwrap(), before);
        assert!(!places.roaming().exists());
        assert!(places.roaming().with_file_name("ardoise-old.toml").exists());
    }

    /// A write-protected stick that comes back under another letter, or a folder moved.
    #[test]
    fn the_settings_follow_a_program_folder_that_moved() {
        let mut places = Places::new(Some(&PORTABLE.replace('\n', "\r\n")), None);
        places.write_protect(true);
        let change = |s: &mut Settings| s.set_library("PC-A", PathBuf::from(r"D:\B"));
        places.store("PC-A").update(change).unwrap();
        let moved = places.tmp.path().join("moved");
        fs::rename(&places.exe, &moved).unwrap();
        places.exe = moved;
        let loaded = places.store("PC-A").load().unwrap();
        places.write_protect(false);
        assert_eq!(loaded.library_for("PC-A"), Some(Path::new(r"D:\B")));
    }

    /// The file under `%APPDATA%` held by another program when its content joins the one next to
    /// the exe: what counts is never older than what was last said to be saved.
    #[cfg(windows)]
    #[test]
    fn a_file_that_cannot_be_put_away_still_counts() {
        use std::os::windows::fs::OpenOptionsExt;
        let places = Places::new(Some(PORTABLE), None);
        places.write_protect(true);
        let store = places.store("PC-A");
        store.update(|s| s.theme = Theme::Dark).unwrap();
        places.write_protect(false);
        // Others may read it, not replace or rename it.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(places.roaming())
            .unwrap();
        let saved = store.update(|s| s.language = Language::En);
        let meanwhile = store.load().unwrap();
        drop(held);
        assert_eq!(meanwhile.theme, Theme::Dark);
        assert_eq!(saved.is_ok(), meanwhile.language == Language::En);
        let saved = store.update(|s| s.language = Language::En).unwrap();
        assert_eq!((saved.theme, saved.language), (Theme::Dark, Language::En));
        assert_eq!(store.path(), places.portable());
        assert_eq!(store.load().unwrap(), saved);
    }

    /// The error names the file that is damaged, whichever it is.
    #[test]
    fn an_error_names_the_damaged_file() {
        let places = Places::new(Some(PORTABLE), None);
        places.write_protect(true);
        let store = places.store("PC-A");
        store.update(|s| s.theme = Theme::Dark).unwrap();
        let text = fs::read_to_string(places.roaming()).unwrap();
        fs::write(places.roaming(), text.replace("theme =", "theme")).unwrap();
        let error = store.load().unwrap_err();
        places.write_protect(false);
        let SettingsError::Parse { path, .. } = error else {
            panic!("{error}");
        };
        assert_eq!(path, places.roaming());
        assert_eq!(store.path(), places.roaming());
        assert!(store.update(|_| {}).is_err(), "never overwritten");
    }

    /// Two options changed at the same time, the first write held up by a sync client.
    #[test]
    fn changes_made_at_the_same_time_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let (started, start) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let first = &store;
            scope.spawn(move || {
                first
                    .update(|s| {
                        started.send(()).unwrap();
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        s.theme = Theme::Dark;
                    })
                    .unwrap();
            });
            start.recv().unwrap();
            // Another handle on the same file, as in another command.
            store.clone().update(|s| s.language = Language::En).unwrap();
        });
        let settings = store.load().unwrap();
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.language, Language::En);
    }

    /// A sync client or an antivirus holds the file for a moment.
    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_is_read_all_the_same() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let saved = store.update(|s| s.language = Language::Fr).unwrap();
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(store.path())
            .unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(60));
                drop(held);
            });
            assert_eq!(store.load().unwrap(), saved);
        });
    }

    #[test]
    fn library_accessors() {
        let mut settings = Settings::default();
        assert_eq!(settings.library_for("PC-A"), None);
        settings.set_library("PC-A", PathBuf::from(r"C:\One"));
        settings.set_library("PC-A", PathBuf::from(r"C:\Two"));
        settings.set_library("PC-B", PathBuf::from(r"D:\Three"));
        assert_eq!(settings.library_for("PC-A"), Some(Path::new(r"C:\Two")));
        assert_eq!(settings.library_for("PC-B"), Some(Path::new(r"D:\Three")));
        assert_eq!(settings.library_for("PC-C"), None);
    }

    #[test]
    fn machine_name_is_never_empty() {
        assert!(!machine_name().is_empty());
    }

    #[test]
    fn auto_export_folders_stay_inside_the_library() {
        let folder = |text: &str| {
            AutoExport {
                folder: text.into(),
                ..AutoExport::default()
            }
            .relative_folder()
        };
        assert_eq!(folder("Exports"), Some(PathBuf::from("Exports")));
        assert_eq!(
            folder("/Exports\\PDF/"),
            Some(PathBuf::from("Exports").join("PDF"))
        );
        for bad in [
            "",
            " / ",
            "..",
            "a/../b",
            "C:/x",
            "_ardoise",
            "_Ardoise/x",
            ".ardoise",
        ] {
            assert_eq!(folder(bad), None, "{bad}");
        }
        assert_eq!(AutoExport::default().format, AutoExportFormat::Off);
    }

    #[test]
    fn auto_export_is_off_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        for text in [None, Some("theme = \"light\"\n"), Some("[auto_export]\n")] {
            if let Some(text) = text {
                fs::write(store.path(), text).unwrap();
            }
            let settings = store.load().unwrap();
            assert_eq!(settings.auto_export.format, AutoExportFormat::Off);
            assert_eq!(settings.auto_export.folder, DEFAULT_AUTO_EXPORT_FOLDER);
            assert_eq!(settings.auto_export, AutoExport::default());
        }
    }

    #[test]
    fn auto_export_values_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        for (text, format) in [
            ("off", AutoExportFormat::Off),
            ("pdf", AutoExportFormat::Pdf),
            ("png", AutoExportFormat::Png),
        ] {
            fs::write(
                store.path(),
                format!("[auto_export]\nformat = \"{text}\"\nfolder = \"Lecture/Tel\"\n"),
            )
            .unwrap();
            let auto = store.load().unwrap().auto_export;
            assert_eq!(auto.format, format);
            assert_eq!(auto.folder, "Lecture/Tel");
            assert_eq!(
                auto.relative_folder(),
                Some(Path::new("Lecture").join("Tel"))
            );
        }
        // Only the format given: the folder keeps its default.
        fs::write(store.path(), "[auto_export]\nformat = \"pdf\"\n").unwrap();
        let auto = store.load().unwrap().auto_export;
        assert_eq!(auto.format, AutoExportFormat::Pdf);
        assert_eq!(auto.folder, DEFAULT_AUTO_EXPORT_FOLDER);
    }

    #[test]
    fn an_unknown_auto_export_format_loads_as_off_and_is_written_back_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        // A newer version on another PC wrote a format this one does not know.
        fs::write(
            store.path(),
            "[auto_export]\nformat = \"jpg\"\nfolder = \"Tel\"\n",
        )
        .unwrap();
        let auto = store.load().unwrap().auto_export;
        assert_eq!(auto.format, AutoExportFormat::Unknown("jpg".into()));
        assert!(!auto.format.is_active());
        assert_eq!(auto.format.known(), AutoExportFormat::Off);
        assert_eq!(auto.folder, "Tel");

        // Another setting changed: the value is still there.
        store.update(|s| s.theme = Theme::Dark).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("format = \"jpg\""), "{text}");
        // Known formats are active.
        assert!(AutoExportFormat::Pdf.is_active() && AutoExportFormat::Png.is_active());
        assert!(!AutoExportFormat::Off.is_active());
    }

    #[test]
    fn microphone_and_openh264_are_per_machine_and_kept_with_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "[machines.\"PC-A\"]\nlibrary = 'C:\\Lib'\nfuture = 3\n\n[machines.\"PC-B\"]\nmicrophone = \"wasapi:B\"\n",
        )
        .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.microphone_for("PC-A"), None);
        assert!(!loaded.openh264_allowed("PC-A"));
        assert_eq!(loaded.microphone_for("PC-B"), Some("wasapi:B"));

        let updated = store
            .update(|s| {
                s.set_microphone("PC-A", Some("wasapi:{0.0.1.00000000}.{abc}".into()));
                s.set_openh264_allowed("PC-A", true);
            })
            .unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, updated);
        assert_eq!(
            reloaded.microphone_for("PC-A"),
            Some("wasapi:{0.0.1.00000000}.{abc}")
        );
        assert!(reloaded.openh264_allowed("PC-A"));
        let machine = &reloaded.machines["PC-A"];
        assert_eq!(machine.library.as_deref(), Some(Path::new(r"C:\Lib")));
        assert_eq!(machine.extra["future"].as_integer(), Some(3));
        // The other PC keeps its own choice and does not get the fallback.
        assert_eq!(reloaded.microphone_for("PC-B"), Some("wasapi:B"));
        assert!(!reloaded.openh264_allowed("PC-B"));
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("openh264 = true"), "{text}");

        // Back to the defaults: the keys go away, the rest stays.
        store
            .update(|s| {
                s.set_microphone("PC-A", None);
                s.set_openh264_allowed("PC-A", false);
            })
            .unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains("openh264"), "{text}");
        assert!(!text.contains("wasapi:{"), "{text}");
        assert!(text.contains("future = 3"), "{text}");
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.microphone_for("PC-A"), None);
        assert!(!reloaded.openh264_allowed("PC-A"));
    }

    #[test]
    fn defaults_do_not_create_a_machine_section() {
        let mut settings = Settings::default();
        settings.set_microphone("PC-A", None);
        settings.set_openh264_allowed("PC-A", false);
        assert!(settings.machines.is_empty());
        settings.set_openh264_allowed("PC-A", true);
        assert!(settings.openh264_allowed("PC-A"));
        settings.set_microphone("PC-C", Some("Micro USB".into()));
        assert_eq!(settings.microphone_for("PC-C"), Some("Micro USB"));
        assert_eq!(settings.machines.len(), 2);
    }

    #[test]
    fn the_handwriting_language_is_shared_and_keeps_unknown_values() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        assert_eq!(
            store.load().unwrap().handwriting.language,
            HandwritingLanguage::Auto
        );
        store
            .update(|s| s.handwriting.language = HandwritingLanguage::En)
            .unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("[handwriting]"), "{text}");
        assert!(text.contains("language = \"en\""), "{text}");
        // Not per machine: another PC reads the same choice.
        let other = SettingsStore::locate(dir.path(), dir.path(), "PC-B");
        assert_eq!(
            other.load().unwrap().handwriting.language,
            HandwritingLanguage::En
        );

        // A value of a newer version works as auto and survives another change.
        fs::write(
            store.path(),
            "[handwriting]\nlanguage = \"de\"\nengine = \"x\"\n",
        )
        .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(
            loaded.handwriting.language,
            HandwritingLanguage::Unknown("de".into())
        );
        assert_eq!(
            loaded.handwriting.language.known(),
            HandwritingLanguage::Auto
        );
        store.update(|s| s.theme = Theme::Dark).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("language = \"de\""), "{text}");
        assert!(text.contains("engine = \"x\""), "{text}");
        assert_eq!(HandwritingLanguage::Fr.known(), HandwritingLanguage::Fr);
    }

    #[test]
    fn the_share_port_is_shared_defaults_to_8765_and_keeps_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        assert_eq!(store.load().unwrap().share.port, DEFAULT_SHARE_PORT);
        assert_eq!(DEFAULT_SHARE_PORT, 8765);

        fs::write(store.path(), "[share]\nport = 18765\nfuture = \"x\"\n").unwrap();
        // Not per machine: another PC reads the same port.
        let other = SettingsStore::locate(dir.path(), dir.path(), "PC-B");
        assert_eq!(other.load().unwrap().share.port, 18765);
        store.update(|s| s.theme = Theme::Dark).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("[share]"), "{text}");
        assert!(text.contains("port = 18765"), "{text}");
        assert!(text.contains("future = \"x\""), "{text}");

        // A zero, out of range or mistyped port loads as the default, and the rest of the file
        // is still read.
        for wrong in ["0", "70000", "-1", "\"huit\"", "87.65"] {
            fs::write(
                store.path(),
                format!("theme = \"dark\"\n\n[share]\nport = {wrong}\n"),
            )
            .unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(loaded.share.port, DEFAULT_SHARE_PORT, "{wrong}");
            assert_eq!(loaded.theme, Theme::Dark, "{wrong}");
        }
    }

    #[test]
    fn the_share_port_of_a_machine_overrides_the_shared_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let loaded = store.load().unwrap();
        assert_eq!(loaded.share_port_for("PC-A"), DEFAULT_SHARE_PORT);
        assert_eq!(loaded.machine_share_port("PC-A"), None);

        // A machine's port wins over `[share] port`; another machine keeps the shared one.
        fs::write(
            store.path(),
            "[share]
port = 18765

[machines.\"PC-A\"]
share_port = 8766
monitor = 2
",
        )
        .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.share_port_for("PC-A"), 8766);
        assert_eq!(loaded.machine_share_port("PC-A"), Some(8766));
        assert_eq!(loaded.share_port_for("PC-B"), 18765);

        // Saved atomically with the rest, unknown keys kept; no section made for nothing.
        store
            .update(|s| {
                s.set_share_port("PC-B", None);
                s.set_share_port("PC-C", Some(9000));
            })
            .unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.share_port_for("PC-A"), 8766);
        assert_eq!(reloaded.share_port_for("PC-C"), 9000);
        assert!(!reloaded.machines.contains_key("PC-B"));
        assert_eq!(
            reloaded.machines["PC-A"].extra["monitor"].as_integer(),
            Some(2)
        );
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("share_port = 8766"), "{text}");
        assert!(text.contains("port = 18765"), "{text}");

        // Cleared: the machine follows `[share] port` again, the file no longer says it.
        store.update(|s| s.set_share_port("PC-A", None)).unwrap();
        let cleared = store.load().unwrap();
        assert_eq!(cleared.share_port_for("PC-A"), 18765);
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains("share_port = 8766"), "{text}");
        assert!(text.contains("share_port = 9000"), "{text}");
    }

    #[test]
    fn the_shape_settings_default_to_the_thresholds_of_before_m15() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        for text in [None, Some("theme = \"light\"\n"), Some("[shapes]\n")] {
            if let Some(text) = text {
                fs::write(store.path(), text).unwrap();
            }
            let shapes = store.load().unwrap().shapes;
            assert_eq!(shapes, ShapeSettings::default());
            assert_eq!(shapes.tolerance, 3);
            assert_eq!(shapes.min_size_mm, 10.0);
            assert!(shapes.snap_angle && shapes.snap_round);
            assert_eq!(shapes.snap_angle_deg, 4.0);
            assert_eq!(shapes.snap_round_percent, 10.0);
            assert_eq!(shapes.tuning(), ShapeTuning::default());
        }
    }

    #[test]
    fn the_shape_settings_are_shared_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let chosen = ShapeSettings {
            tolerance: 5,
            min_size_mm: 7.5,
            snap_angle: false,
            snap_angle_deg: 2.0,
            snap_round: true,
            snap_round_percent: 15.0,
            extra: toml::Table::new(),
        };
        let saved = store.update(|s| s.shapes = chosen.clone()).unwrap();
        assert_eq!(saved.shapes, chosen);
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("[shapes]"), "{text}");
        assert!(text.contains("tolerance = 5"), "{text}");
        assert!(text.contains("min_size_mm = 7.5"), "{text}");
        assert!(text.contains("snap_angle = false"), "{text}");
        assert!(text.contains("snap_angle_deg = 2.0"), "{text}");
        assert!(text.contains("snap_round = true"), "{text}");
        assert!(text.contains("snap_round_percent = 15.0"), "{text}");
        // Another PC (another machine name) reads the same values: they are not in a machine
        // section.
        let other = SettingsStore::locate(dir.path(), dir.path(), "PC-B");
        assert_eq!(other.load().unwrap().shapes, chosen);
        assert!(!text.contains("[machines.PC-A]"), "{text}");
        // A box that is off gives `None`, and keeps its value for when it is ticked again.
        let tuning = chosen.tuning();
        assert_eq!(tuning.snap_angle_deg, None);
        assert_eq!(tuning.snap_round_percent, Some(15.0));
        assert_eq!(store.load().unwrap().shapes.snap_angle_deg, 2.0);
    }

    #[test]
    fn shape_settings_are_brought_within_their_limits() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "[shapes]\ntolerance = 9\nmin_size_mm = 2\nsnap_angle_deg = 45.5\nsnap_round_percent = 0.5\n",
        )
        .unwrap();
        let shapes = store.load().unwrap().shapes;
        assert_eq!(shapes.tolerance, 5);
        assert_eq!(shapes.min_size_mm, 5.0);
        assert_eq!(shapes.snap_angle_deg, 10.0);
        assert_eq!(shapes.snap_round_percent, 2.0);
        fs::write(
            store.path(),
            "[shapes]\ntolerance = -3\nmin_size_mm = 100\nsnap_angle_deg = 0\nsnap_round_percent = 99\n",
        )
        .unwrap();
        let shapes = store.load().unwrap().shapes;
        assert_eq!(shapes.tolerance, 1);
        assert_eq!(shapes.min_size_mm, 25.0);
        assert_eq!(shapes.snap_angle_deg, 1.0);
        assert_eq!(shapes.snap_round_percent, 20.0);
        // Setting an out of range value stores the value within the limits.
        let updated = store
            .update(|s| {
                s.shapes.tolerance = 0;
                s.shapes.min_size_mm = f64::NAN;
                s.shapes.snap_round_percent = 500.0;
            })
            .unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("tolerance = 1"), "{text}");
        assert!(text.contains("min_size_mm = 10.0"), "{text}");
        assert!(text.contains("snap_round_percent = 20.0"), "{text}");
        assert_eq!(store.load().unwrap().shapes.tolerance, 1);
        // The value in memory is as given; what is used and stored is within the limits.
        assert_eq!(updated.shapes.snap_round_percent, 500.0);
        assert_eq!(updated.shapes.tuning().snap_round_percent, Some(20.0));
        assert_eq!(updated.shapes.clone().clamped().snap_round_percent, 20.0);
    }

    #[test]
    fn a_wrong_shape_value_takes_its_default_without_spoiling_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        for wrong in ["\"x\"", "true", "[1]", "{ a = 1 }", "nan", "inf"] {
            fs::write(
                store.path(),
                format!(
                    "theme = \"dark\"\n\n[shapes]\ntolerance = {wrong}\nmin_size_mm = {wrong}\nsnap_angle = {wrong}\nsnap_angle_deg = {wrong}\nsnap_round = {wrong}\nsnap_round_percent = 12\n"
                ),
            )
            .unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(loaded.theme, Theme::Dark, "{wrong}");
            let shapes = loaded.shapes;
            assert_eq!(shapes.tolerance, 3, "{wrong}");
            assert_eq!(shapes.min_size_mm, 10.0, "{wrong}");
            // A boolean is a boolean; anything else is the default (on).
            assert!(shapes.snap_angle && shapes.snap_round, "{wrong}");
            assert_eq!(shapes.snap_angle_deg, 4.0, "{wrong}");
            assert_eq!(shapes.snap_round_percent, 12.0, "{wrong}");
        }
        fs::write(
            store.path(),
            "[shapes]\nsnap_angle = false\nsnap_round = \"no\"\n",
        )
        .unwrap();
        let shapes = store.load().unwrap().shapes;
        assert!(!shapes.snap_angle && shapes.snap_round);
        // A whole number is fine for a float, a float for the integer (rounded).
        fs::write(
            store.path(),
            "[shapes]\ntolerance = 2.6\nmin_size_mm = 12\n",
        )
        .unwrap();
        let shapes = store.load().unwrap().shapes;
        assert_eq!((shapes.tolerance, shapes.min_size_mm), (3, 12.0));
    }

    #[test]
    fn the_shape_settings_keep_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "future_flag = true\n\n[shapes]\ntolerance = 2\nstraight_arrows = \"yes\"\n\n[shapes.future]\nanswer = 42\n",
        )
        .unwrap();
        let updated = store.update(|s| s.shapes.min_size_mm = 20.0).unwrap();
        assert_eq!(updated.shapes.tolerance, 2);
        assert_eq!(updated.shapes.min_size_mm, 20.0);
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.shapes, updated.shapes);
        assert_eq!(
            reloaded.shapes.extra["straight_arrows"].as_str(),
            Some("yes")
        );
        assert_eq!(
            reloaded.shapes.extra["future"]["answer"].as_integer(),
            Some(42)
        );
        assert_eq!(reloaded.extra["future_flag"].as_bool(), Some(true));
    }

    #[test]
    fn a_wrong_share_port_of_a_machine_loads_as_unset() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        for wrong in ["0", "70000", "-1", "\"huit\"", "87.65", "true"] {
            fs::write(
                store.path(),
                format!(
                    "theme = \"dark\"

[share]
port = 18765

[machines.\"PC-A\"]
share_port = {wrong}
monitor = 2
"
                ),
            )
            .unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(loaded.machine_share_port("PC-A"), None, "{wrong}");
            assert_eq!(loaded.share_port_for("PC-A"), 18765, "{wrong}");
            assert_eq!(loaded.theme, Theme::Dark, "{wrong}");
            assert_eq!(
                loaded.machines["PC-A"].extra["monitor"].as_integer(),
                Some(2)
            );
        }
    }

    #[test]
    fn auto_export_round_trip_keeps_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        fs::write(
            store.path(),
            "future_flag = true\n\n[auto_export]\nformat = \"png\"\nfolder = \"Exports\"\nquality = 90\n\n[auto_export.future]\nanswer = 42\n",
        )
        .unwrap();

        let updated = store
            .update(|s| {
                s.auto_export.format = AutoExportFormat::Pdf;
                s.auto_export.folder = "Lecture".to_owned();
            })
            .unwrap();
        assert_eq!(updated.auto_export.format, AutoExportFormat::Pdf);

        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, updated);
        assert_eq!(reloaded.auto_export.format, AutoExportFormat::Pdf);
        assert_eq!(reloaded.auto_export.folder, "Lecture");
        assert_eq!(reloaded.auto_export.extra["quality"].as_integer(), Some(90));
        assert_eq!(
            reloaded.auto_export.extra["future"]["answer"].as_integer(),
            Some(42)
        );
        assert_eq!(reloaded.extra["future_flag"], toml::Value::Boolean(true));

        // Written as the documented table, with lowercase values.
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("[auto_export]"), "{text}");
        assert!(text.contains("format = \"pdf\""), "{text}");
        assert!(text.contains("folder = \"Lecture\""), "{text}");

        // Another setting changed later leaves the automatic export alone.
        let later = store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(later.auto_export, reloaded.auto_export);
    }

    #[test]
    fn the_hand_of_older_files_becomes_an_orientation() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let orientation = |toml: &str| {
            fs::write(store.path(), toml).unwrap();
            store.load().unwrap().tablet.orientation
        };
        assert_eq!(orientation(""), Orientation::Landscape);
        assert_eq!(
            orientation(
                "[tablet]
hand = \"right\"
"
            ),
            Orientation::Landscape
        );
        assert_eq!(
            orientation(
                "[tablet]
hand = \"left\"
"
            ),
            Orientation::LandscapeFlipped
        );
        assert_eq!(
            orientation(
                "[tablet]
hand = \"both\"
"
            ),
            Orientation::Landscape
        );
        for known in Orientation::ALL {
            let text = format!(
                "[tablet]
orientation = \"{}\"
",
                String::from(known)
            );
            assert_eq!(orientation(&text), known);
        }

        // An older file is read, then written with both keys; the other keys stay.
        fs::write(
            store.path(),
            "[tablet]
hand = \"left\"
button = \"newLayer\"
future = 1
",
        )
        .unwrap();
        let updated = store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(updated.tablet.orientation, Orientation::LandscapeFlipped);
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(
            text.contains("orientation = \"landscapeFlipped\""),
            "{text}"
        );
        assert!(text.contains("hand = \"left\""), "{text}");
        assert!(text.contains("future = 1"), "{text}");
        assert_eq!(
            store.load().unwrap().tablet.orientation,
            Orientation::LandscapeFlipped
        );
    }

    #[test]
    fn both_orientation_keys_load_and_an_older_reader_still_accepts_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let orientation = |toml: &str| {
            fs::write(store.path(), toml).unwrap();
            store.load().unwrap().tablet.orientation
        };
        // An older exe shared the file: its `hand` sits next to our `orientation`; ours wins.
        assert_eq!(
            orientation(
                "[tablet]
orientation = \"portraitLeft\"
hand = \"right\"
"
            ),
            Orientation::PortraitLeft
        );
        assert_eq!(
            orientation(
                "[tablet]
hand = \"left\"
orientation = \"landscape\"
"
            ),
            Orientation::Landscape
        );
        assert_eq!(
            orientation(
                "[tablet]
hand = \"left\"
"
            ),
            Orientation::LandscapeFlipped
        );
        assert_eq!(
            orientation(
                "[tablet]
orientation = \"portraitRight\"
"
            ),
            Orientation::PortraitRight
        );

        // A file with both keys keeps the other settings (the library path of `[machines]`).
        fs::write(
            store.path(),
            "[tablet]
orientation = \"portraitLeft\"
hand = \"right\"
button = \"newLayer\"
",
        )
        .unwrap();
        let updated = store.update(|s| s.theme = Theme::Dark).unwrap();
        assert_eq!(updated.tablet.orientation, Orientation::PortraitLeft);
        assert_eq!(updated.tablet.button, LiveButton::NewLayer);

        // What we write is read by a struct that only knows `hand` and keeps the rest.
        #[derive(Deserialize)]
        struct OlderTablet {
            hand: String,
            #[serde(flatten)]
            rest: toml::Table,
        }
        #[derive(Deserialize)]
        struct OlderFile {
            tablet: OlderTablet,
        }
        for (held, hand) in [
            (Orientation::Landscape, "right"),
            (Orientation::LandscapeFlipped, "left"),
            (Orientation::PortraitLeft, "right"),
            (Orientation::PortraitRight, "right"),
        ] {
            store.update(|s| s.tablet.orientation = held).unwrap();
            let text = fs::read_to_string(store.path()).unwrap();
            let older: OlderFile = toml::from_str(&text).unwrap();
            assert_eq!(older.tablet.hand, hand, "{text}");
            assert!(older.tablet.rest.contains_key("orientation"), "{text}");
            assert_eq!(store.load().unwrap().tablet.orientation, held);
        }
    }

    #[test]
    fn orientations_turn_pages_by_quarter_turns() {
        assert_eq!(Orientation::default(), Orientation::Landscape);
        for (i, orientation) in Orientation::ALL.into_iter().enumerate() {
            assert_eq!(
                Orientation::from_quarter_turns(orientation.quarter_turns()),
                orientation,
                "{i}"
            );
            assert_eq!(orientation.turns_from(orientation), 0);
            assert_eq!(
                orientation.is_portrait(),
                orientation.quarter_turns() % 2 == 1
            );
        }
        assert_eq!(
            Orientation::Landscape.page_size(29_700, 21_600),
            (29_700, 21_600)
        );
        assert_eq!(
            Orientation::LandscapeFlipped.page_size(29_700, 21_600),
            (29_700, 21_600)
        );
        assert_eq!(
            Orientation::PortraitLeft.page_size(29_700, 21_600),
            (21_600, 29_700)
        );
        assert_eq!(
            Orientation::PortraitRight.page_size(29_700, 21_600),
            (21_600, 29_700)
        );
        assert_eq!(
            Orientation::PortraitRight.turns_from(Orientation::Landscape),
            3
        );
        assert_eq!(
            Orientation::Landscape.turns_from(Orientation::PortraitRight),
            1
        );
        assert_eq!(
            Orientation::LandscapeFlipped.turns_from(Orientation::PortraitLeft),
            1
        );
    }

    #[test]
    fn the_blackboard_position_is_its_own_setting_and_unknown_words_load_as_upright() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let position = |toml: &str| {
            fs::write(store.path(), toml).unwrap();
            store.load().unwrap().tablet.board_position
        };
        // An older file, an empty one, a word of a newer version: upright.
        assert_eq!(position(""), BoardPosition::ButtonsBottom);
        assert_eq!(
            position("[tablet]\norientation = \"portraitLeft\"\n"),
            BoardPosition::ButtonsBottom
        );
        assert_eq!(
            position("[tablet]\nboard_position = \"buttonsDiagonal\"\n"),
            BoardPosition::ButtonsBottom
        );
        assert_eq!(
            position("[tablet]\nboard_position = 3\n"),
            BoardPosition::ButtonsBottom
        );
        for known in BoardPosition::ALL {
            let text = format!("[tablet]\nboard_position = \"{}\"\n", known.name());
            assert_eq!(position(&text), known);
        }

        // Written next to the Slate's orientation, which it leaves alone; other keys stay.
        fs::write(
            store.path(),
            "[tablet]\norientation = \"portraitRight\"\nfuture = 1\n",
        )
        .unwrap();
        let updated = store
            .update(|s| s.tablet.board_position = BoardPosition::ButtonsLeft)
            .unwrap();
        assert_eq!(updated.tablet.orientation, Orientation::PortraitRight);
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("board_position = \"buttonsLeft\""), "{text}");
        assert!(text.contains("orientation = \"portraitRight\""), "{text}");
        assert!(text.contains("future = 1"), "{text}");
        let loaded = store.load().unwrap().tablet;
        assert_eq!(loaded.board_position, BoardPosition::ButtonsLeft);
        assert_eq!(loaded.orientation, Orientation::PortraitRight);
        assert!(!loaded.extra.contains_key("board_position"));

        // An older Ardoise (no such field) keeps the key in its unknown keys.
        #[derive(Deserialize)]
        struct OlderTablet {
            #[serde(flatten)]
            rest: toml::Table,
        }
        #[derive(Deserialize)]
        struct OlderFile {
            tablet: OlderTablet,
        }
        let older: OlderFile = toml::from_str(&text).unwrap();
        assert_eq!(
            older.tablet.rest.get("board_position"),
            Some(&toml::Value::String("buttonsLeft".into()))
        );
    }

    #[test]
    fn blackboard_positions_are_quarter_turns_named_on_the_wire_as_in_the_file() {
        assert_eq!(BoardPosition::default(), BoardPosition::ButtonsBottom);
        // The table of `drawingTurns` (app/ui/src/lib/board-position.ts).
        let turns: Vec<(BoardPosition, u8)> = BoardPosition::ALL
            .into_iter()
            .map(|p| (p, p.quarter_turns()))
            .collect();
        assert_eq!(
            turns,
            [
                (BoardPosition::ButtonsBottom, 0),
                (BoardPosition::ButtonsTop, 2),
                (BoardPosition::ButtonsRight, 3),
                (BoardPosition::ButtonsLeft, 1),
            ]
        );
        for position in BoardPosition::ALL {
            assert_eq!(BoardPosition::from_name(position.name()), Some(position));
            assert_eq!(
                serde_json::to_value(position).unwrap(),
                serde_json::Value::String(position.name().into())
            );
            assert_eq!(
                serde_json::from_value::<BoardPosition>(position.name().into()).unwrap(),
                position
            );
            let (width, height) = position.page_size(20_500, 27_200);
            assert_eq!(position.is_landscape(), width > height, "{position:?}");
        }
        assert!(!BoardPosition::ButtonsBottom.is_landscape());
        assert!(!BoardPosition::ButtonsTop.is_landscape());
        assert!(BoardPosition::ButtonsLeft.is_landscape());
        assert!(BoardPosition::ButtonsRight.is_landscape());
        // On the wire, a word it does not know is refused (the interface's own check).
        for bad in ["buttonsDiagonal", "ButtonsBottom", "landscape", ""] {
            assert!(
                serde_json::from_value::<BoardPosition>(bad.into()).is_err(),
                "{bad}"
            );
            assert_eq!(BoardPosition::from_name(bad), None, "{bad}");
        }
    }
}
