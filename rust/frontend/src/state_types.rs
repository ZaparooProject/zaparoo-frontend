//! Explicit text boundaries for UI enums. Disk/API vocabulary stays unchanged.

use crate::{
    ErrorKind, OnlineLinkPhase, Orientation, PairPhase, PaneSide, Screen, SettingsPage, TileSize,
    VideoStandard,
};

/// The detail pane's side as the view's enum
/// (`media_list::PaneSide::resolve` reads the settings).
pub fn pane_side(side: zaparoo_app::media_list::PaneSide) -> PaneSide {
    use zaparoo_app::media_list::PaneSide as Rules;
    match side {
        Rules::Right => PaneSide::Right,
        Rules::Left => PaneSide::Left,
        Rules::Below => PaneSide::Below,
    }
}

/// The view's detail pane side as the list rules' own.
pub fn pane_side_rule(side: PaneSide) -> zaparoo_app::media_list::PaneSide {
    use zaparoo_app::media_list::PaneSide as Rules;
    match side {
        PaneSide::Right => Rules::Right,
        PaneSide::Left => Rules::Left,
        PaneSide::Below => Rules::Below,
    }
}

/// A tile size setting's token (the Hub's or the grids') as the view's enum;
/// anything unknown reads as medium (`sizing::TileSize::from_token`).
pub fn tile_size(token: &str) -> TileSize {
    use zaparoo_app::sizing::TileSize as Rules;
    match Rules::from_token(token) {
        Rules::Small => TileSize::Small,
        Rules::Medium => TileSize::Medium,
        Rules::Large => TileSize::Large,
    }
}

/// The view's tile size as the sizing rules' own.
pub fn tile_size_rule(size: TileSize) -> zaparoo_app::sizing::TileSize {
    use zaparoo_app::sizing::TileSize as Rules;
    match size {
        TileSize::Small => Rules::Small,
        TileSize::Medium => Rules::Medium,
        TileSize::Large => Rules::Large,
    }
}

macro_rules! tokens {
    ($ty:ident { $($variant:ident => $token:literal),+ $(,)? }) => {
        impl $ty {
            pub fn token(self) -> &'static str {
                match self { $(Self::$variant => $token),+ }
            }
        }
        impl TryFrom<&str> for $ty {
            type Error = &'static str;
            fn try_from(token: &str) -> Result<Self, Self::Error> {
                match token {
                    $($token => Ok(Self::$variant),)+
                    _ => Err(concat!("unknown ", stringify!($ty), " token")),
                }
            }
        }
    };
}

tokens!(Screen {
    Hub => "hub", Systems => "systems", FavoriteSystems => "favorite-systems",
    Games => "games", Favorites => "favorites", Recents => "recents",
    Search => "search", SearchResults => "search-results",
    Settings => "settings", About => "about", Credits => "credits", HubItems => "hub-items", Update => "update", Rename => "rename",
    RaLogin => "ra-login", FileBrowser => "file-browser", Decks => "decks", Deck => "deck",
    TopPlayed => "top-played", TopPlayedSystems => "top-played-systems",
    ListGroups => "list-groups", TopPlayedGroups => "top-played-groups", Music => "music",
    GamePicker => "game-picker", Recommended => "recommended",
    ProfilePicker => "profile-picker", FirstStart => "first-start", Start => "start", None => "",
});
tokens!(SettingsPage {
    Root => "", Appearance => "pageAppearance", Library => "pageLibraryData",
    Online => "pageOnline", Display => "pageDisplayInterface", Controls => "pageControlsInput",
    Language => "pageLanguage", About => "pageSupportAbout",
    Controllers => "pageControllers", PairedControllers => "pagePairedControllers",
    Browsing => "pageBrowsing", RetroAchievements => "pageRetroAchievements",
    Screensaver => "pageScreensaver",
    Readers => "pageReaders", ReaderDetail => "pageReaderDetail", AddReader => "pageAddReader",
    AddReaderPort => "pageAddReaderPort", AddReaderOptions => "pageAddReaderOptions",
    ReaderTypes => "pageReaderTypes", LaunchGuard => "pageLaunchGuard",
    Mappings => "pageMappings", TokenInspector => "pageTokenInspector",
    Profiles => "pageProfiles", ProfileEdit => "pageProfileEdit",
    PlaytimeLimits => "pagePlaytimeLimits", GameVersions => "pageGameVersions",
    PairedDevices => "pagePairedDevices", IgnoredSystems => "pageIgnoredSystems",
    DeviceSetup => "pageDeviceSetup", SetupFolders => "pageSetupFolders",
    SetupEmulators => "pageSetupEmulators", Accessibility => "pageAccessibility",
});
tokens!(Orientation { Horizontal => "horizontal", Cw => "cw", Ccw => "ccw" });
tokens!(VideoStandard { Ntsc => "ntsc", Pal => "pal" });
tokens!(ErrorKind {
    Generic => "", Launch => "launch", LaunchRepair => "launch_repair", Favorite => "favorite",
    Collection => "collection", DeckList => "deck_list", DeckUpdate => "deck_update",
    DeckCreate => "deck_create",
    MediaVisibility => "media_visibility", MediaBusy => "media_busy", GameEdit => "game_edit", AddToHub => "add_to_hub",
    SaveToHub => "save_to_hub",
    MediaIndex => "media_index", MediaScrape => "media_scrape", MediaScrapers => "media_scrapers",
    MediaCancel => "media_cancel", Launcher => "launcher", LauncherSave => "launcher_save",
    DiscList => "disc_list", VersionList => "version_list", SimilarList => "similar_list",
    QrCode => "qr_code", CardWrite => "card_write", Setting => "setting",
    Pairing => "pairing", Online => "online", Backup => "backup", LocalBackup => "local_backup",
    ConfigFile => "config_file",
    ImagePicker => "image_picker", Music => "music", Bluetooth => "bluetooth",
    Mapping => "mapping", PlaytimeExtend => "playtime_extend", KioskRefused => "kiosk_refused",
    OpenPage => "open_page", FolderRemove => "folder_remove", Power => "power",
});

impl From<zaparoo_app::branding::HeaderLogo> for crate::HeaderLogo {
    fn from(value: zaparoo_app::branding::HeaderLogo) -> Self {
        match value {
            zaparoo_app::branding::HeaderLogo::Zaparoo => Self::Zaparoo,
            zaparoo_app::branding::HeaderLogo::Custom => Self::Custom,
            zaparoo_app::branding::HeaderLogo::None => Self::None,
        }
    }
}

impl From<zaparoo_app::screensaver::Style> for crate::ScreensaverStyle {
    /// Random never reaches the view (`screensaver::resolve` picks first);
    /// it maps to Bouncing so the match stays total.
    fn from(value: zaparoo_app::screensaver::Style) -> Self {
        use zaparoo_app::screensaver::Style;
        match value {
            Style::Bouncing | Style::Random => Self::Bouncing,
            Style::SpinningLogo => Self::SpinningLogo,
            Style::SystemLogos => Self::SystemLogos,
            Style::CoverWall => Self::CoverWall,
            Style::Slideshow => Self::Slideshow,
            Style::RecentGames => Self::RecentGames,
            Style::PaddleClock => Self::PaddleClock,
            Style::Starfield => Self::Starfield,
            Style::Flyby => Self::Flyby,
            Style::Aquarium => Self::Aquarium,
            Style::Polygons => Self::Polygons,
            Style::Snakes => Self::Snakes,
            Style::Life => Self::Life,
            Style::Maze => Self::Maze,
        }
    }
}

impl From<zaparoo_app::screensaver::Bouncing> for crate::SaverBouncing {
    fn from(value: zaparoo_app::screensaver::Bouncing) -> Self {
        use zaparoo_app::screensaver::Bouncing;
        match value {
            Bouncing::Logo => Self::Logo,
            Bouncing::Clock => Self::Clock,
            Bouncing::RecentGame => Self::RecentGame,
        }
    }
}

impl From<zaparoo_app::tate::Empty> for crate::EmptyReason {
    fn from(value: zaparoo_app::tate::Empty) -> Self {
        match value {
            zaparoo_app::tate::Empty::NoneInSystem => Self::NoneInSystem,
            zaparoo_app::tate::Empty::NoMatch => Self::NoMatch,
            zaparoo_app::tate::Empty::NoVertical => Self::NoVertical,
        }
    }
}

impl From<zaparoo_app::hub::Reason> for crate::DisabledReason {
    fn from(value: zaparoo_app::hub::Reason) -> Self {
        match value {
            zaparoo_app::hub::Reason::None => Self::None,
            zaparoo_app::hub::Reason::NoRecentGames => Self::NoRecentGames,
            zaparoo_app::hub::Reason::NoInternet => Self::NoInternet,
            zaparoo_app::hub::Reason::NotAvailable => Self::NotAvailable,
            zaparoo_app::hub::Reason::DeckMissing => Self::DeckMissing,
        }
    }
}

impl From<zaparoo_app::settings::Control> for crate::ControlKind {
    fn from(value: zaparoo_app::settings::Control) -> Self {
        use zaparoo_app::settings::Control;
        match value {
            Control::Picker => Self::Picker,
            Control::Toggle => Self::Toggle,
            Control::Action => Self::Action,
            Control::Navigate => Self::Navigate,
            Control::TriToggle => Self::TriToggle,
            Control::Info => Self::Info,
            Control::Notice => Self::Notice,
            Control::Slider => Self::Slider,
            Control::Device => Self::Device,
        }
    }
}

impl From<zaparoo_app::media_setup::ScopeKind> for crate::ScopeKind {
    fn from(value: zaparoo_app::media_setup::ScopeKind) -> Self {
        match value {
            zaparoo_app::media_setup::ScopeKind::All => Self::All,
            zaparoo_app::media_setup::ScopeKind::Category => Self::Category,
            zaparoo_app::media_setup::ScopeKind::System => Self::System,
            zaparoo_app::media_setup::ScopeKind::Systems => Self::Systems,
            zaparoo_app::media_setup::ScopeKind::Game => Self::Game,
            zaparoo_app::media_setup::ScopeKind::Header => Self::Header,
            zaparoo_app::media_setup::ScopeKind::Selected => Self::Selected,
        }
    }
}

impl From<zaparoo_app::media_setup::Kind> for crate::SetupKind {
    fn from(value: zaparoo_app::media_setup::Kind) -> Self {
        match value {
            zaparoo_app::media_setup::Kind::Index => Self::Index,
            zaparoo_app::media_setup::Kind::Scrape => Self::Scrape,
        }
    }
}

impl From<zaparoo_app::log_upload::Phase> for crate::LogPhase {
    fn from(value: zaparoo_app::log_upload::Phase) -> Self {
        match value {
            zaparoo_app::log_upload::Phase::Uploading => Self::Uploading,
            zaparoo_app::log_upload::Phase::Done => Self::Done,
            zaparoo_app::log_upload::Phase::Failed => Self::Failed,
        }
    }
}

impl From<zaparoo_app::controllers::Reading> for crate::DeviceValue {
    fn from(value: zaparoo_app::controllers::Reading) -> Self {
        use zaparoo_app::controllers::{Level, Reading};
        match value {
            Reading::Wired => Self::Wired,
            Reading::Unreported => Self::None,
            Reading::Charging(None) => Self::Charging,
            Reading::Charging(Some(_)) => Self::ChargingPercent,
            Reading::Charged => Self::Charged,
            Reading::Percent(_) => Self::Percent,
            Reading::Level(Level::Empty) => Self::LevelEmpty,
            Reading::Level(Level::Low) => Self::LevelLow,
            Reading::Level(Level::Medium) => Self::LevelMedium,
            Reading::Level(Level::Full) => Self::LevelFull,
            Reading::Level(Level::Unknown) => Self::LevelUnknown,
        }
    }
}

impl From<zaparoo_app::controllers::DeviceState> for crate::DeviceValue {
    fn from(value: zaparoo_app::controllers::DeviceState) -> Self {
        use zaparoo_app::controllers::DeviceState;
        match value {
            DeviceState::Found => Self::Found,
            DeviceState::Pairing => Self::Pairing,
            DeviceState::Paired => Self::Paired,
            DeviceState::Connected => Self::Connected,
            DeviceState::Failed(_) => Self::Failed,
        }
    }
}

impl From<zaparoo_app::controllers::PairError> for crate::PairFailure {
    fn from(value: zaparoo_app::controllers::PairError) -> Self {
        use zaparoo_app::controllers::PairError;
        match value {
            PairError::PinRequired => Self::PinRequired,
            PairError::NotPowered => Self::NotPowered,
            PairError::Timeout => Self::Timeout,
            PairError::Rejected => Self::Rejected,
            PairError::NotFound => Self::NotFound,
            PairError::Failed => Self::Failed,
        }
    }
}

impl From<zaparoo_app::pairing::Phase> for PairPhase {
    fn from(value: zaparoo_app::pairing::Phase) -> Self {
        use zaparoo_app::pairing::Phase;
        match value {
            Phase::Closed => Self::Closed,
            Phase::Role => Self::Role,
            Phase::Starting => Self::Starting,
            Phase::Showing => Self::Showing,
            Phase::Paired => Self::Paired,
            Phase::Expired => Self::Expired,
        }
    }
}

impl From<zaparoo_app::online_link::Phase> for OnlineLinkPhase {
    fn from(value: zaparoo_app::online_link::Phase) -> Self {
        use zaparoo_app::online_link::Phase;
        match value {
            Phase::Closed => Self::Closed,
            Phase::Starting => Self::Starting,
            Phase::Showing => Self::Showing,
            Phase::Linked => Self::Linked,
            Phase::Failed => Self::Failed,
            Phase::Expired => Self::Expired,
        }
    }
}

impl From<zaparoo_app::status_line::Kind> for crate::StatusKind {
    fn from(value: zaparoo_app::status_line::Kind) -> Self {
        use zaparoo_app::status_line::Kind;
        match value {
            Kind::None => Self::None,
            Kind::Disconnected => Self::Disconnected,
            Kind::Reconnecting => Self::Reconnecting,
            Kind::Connecting => Self::Connecting,
            Kind::CoreError => Self::CoreError,
            Kind::IndexingPaused => Self::IndexingPaused,
            Kind::Indexing => Self::Indexing,
            Kind::Optimizing => Self::Optimizing,
            Kind::ImportingPaused => Self::ImportingPaused,
            Kind::Importing => Self::Importing,
            Kind::IndexedFiles => Self::IndexedFiles,
            Kind::IndexingComplete => Self::IndexingComplete,
            Kind::ImportFailed => Self::ImportFailed,
            Kind::Imported => Self::Imported,
            Kind::PlaytimeWarning => Self::PlaytimeWarning,
            Kind::PlaytimeSessionReached => Self::PlaytimeSessionReached,
            Kind::PlaytimeDailyReached => Self::PlaytimeDailyReached,
            Kind::PlaytimeExtended => Self::PlaytimeExtended,
            Kind::PlaytimeWaived => Self::PlaytimeWaived,
            Kind::Inbox => Self::Inbox,
            Kind::CoreLoader => Self::CoreLoader,
            Kind::CoreNotice => Self::CoreNotice,
            Kind::TokenRead => Self::TokenRead,
            Kind::ScanMediaNotFound => Self::ScanMediaNotFound,
            Kind::ScanInvalidScript => Self::ScanInvalidScript,
            Kind::ScanBlocked => Self::ScanBlocked,
            Kind::ScanProfileRequired => Self::ScanProfileRequired,
            Kind::ScanPlaytimeLimit => Self::ScanPlaytimeLimit,
            Kind::ScanBusy => Self::ScanBusy,
            Kind::ScanBlank => Self::ScanBlank,
            Kind::ScanFailed => Self::ScanFailed,
            Kind::ProfileDataFailed => Self::ProfileDataFailed,
        }
    }
}

/// The screens that list games: a background follows their focused item,
/// and the games layout setting is theirs.
const GAME_LISTS: [Screen; 10] = [
    Screen::Games,
    Screen::Favorites,
    Screen::Recents,
    Screen::SearchResults,
    Screen::Deck,
    Screen::Decks,
    Screen::TopPlayed,
    Screen::Recommended,
    Screen::ListGroups,
    Screen::TopPlayedGroups,
];

/// Whether `screen` is a list of games.
pub(crate) fn is_game_list(screen: Screen) -> bool {
    GAME_LISTS.contains(&screen)
}

pub(crate) fn pick_signal(signal: zaparoo_app::suggestions::Signal) -> crate::PickSignal {
    use zaparoo_app::suggestions::Signal;
    match signal {
        Signal::Played => crate::PickSignal::Played,
        Signal::Favorite => crate::PickSignal::Favorite,
        Signal::Liked => crate::PickSignal::Liked,
        Signal::Deck => crate::PickSignal::Deck,
        Signal::PlayLater => crate::PickSignal::PlayLater,
    }
}

/// The info line as the views take it.
pub(crate) fn info_data(line: &zaparoo_app::info_line::InfoLine) -> crate::InfoLineData {
    let (hours, minutes) = line.play_time.map_or((0, -1), |time| {
        let (hours, minutes) = time.parts();
        (
            i32::try_from(hours).unwrap_or(i32::MAX),
            i32::try_from(minutes).unwrap_or(0),
        )
    });
    crate::InfoLineData {
        name: slint::SharedString::from(line.name.as_str()),
        favorite: line.flags.favorite,
        liked: line.flags.liked,
        disliked: line.flags.disliked,
        play_later: line.flags.play_later,
        versions: i32::try_from(line.versions).unwrap_or(i32::MAX),
        has_play_time: line.play_time.is_some(),
        hours,
        minutes,
        owner: slint::SharedString::from(line.owner.as_str()),
        locked: line.locked,
        hidden: line.hidden,
        item_count: line
            .item_count
            .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX)),
        game_count: line
            .game_count
            .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX)),
        pick: line
            .pick
            .as_ref()
            .map_or(crate::PickSignal::None, |pick| pick_signal(pick.signal)),
        seed: line
            .pick
            .as_ref()
            .map_or_else(slint::SharedString::new, |pick| {
                slint::SharedString::from(pick.seed.as_str())
            }),
        tags: slint::SharedString::from(line.tags.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_vocabulary_round_trips_and_unknowns_are_rejected() {
        for value in [
            Screen::Hub,
            Screen::Systems,
            Screen::FavoriteSystems,
            Screen::Games,
            Screen::Favorites,
            Screen::Recents,
            Screen::Search,
            Screen::SearchResults,
            Screen::Settings,
            Screen::About,
            Screen::Credits,
            Screen::HubItems,
            Screen::Update,
            Screen::Rename,
            Screen::RaLogin,
            Screen::FileBrowser,
            Screen::Decks,
            Screen::Deck,
            Screen::TopPlayed,
            Screen::TopPlayedSystems,
            Screen::ListGroups,
            Screen::TopPlayedGroups,
            Screen::Music,
            Screen::GamePicker,
            Screen::Recommended,
            Screen::ProfilePicker,
            Screen::Start,
            Screen::FirstStart,
            Screen::None,
        ] {
            assert_eq!(Screen::try_from(value.token()), Ok(value));
        }
        for page in [
            SettingsPage::Root,
            SettingsPage::Appearance,
            SettingsPage::Library,
            SettingsPage::Online,
            SettingsPage::Display,
            SettingsPage::Controls,
            SettingsPage::Language,
            SettingsPage::About,
            SettingsPage::Controllers,
            SettingsPage::PairedControllers,
            SettingsPage::Browsing,
            SettingsPage::RetroAchievements,
            SettingsPage::Screensaver,
            SettingsPage::Readers,
            SettingsPage::ReaderDetail,
            SettingsPage::AddReader,
            SettingsPage::AddReaderPort,
            SettingsPage::AddReaderOptions,
            SettingsPage::ReaderTypes,
            SettingsPage::LaunchGuard,
            SettingsPage::Mappings,
            SettingsPage::TokenInspector,
            SettingsPage::Profiles,
            SettingsPage::ProfileEdit,
            SettingsPage::PlaytimeLimits,
            SettingsPage::GameVersions,
            SettingsPage::PairedDevices,
            SettingsPage::IgnoredSystems,
            SettingsPage::DeviceSetup,
            SettingsPage::Accessibility,
            SettingsPage::SetupFolders,
            SettingsPage::SetupEmulators,
        ] {
            assert_eq!(SettingsPage::try_from(page.token()), Ok(page));
        }
        for orientation in [Orientation::Horizontal, Orientation::Cw, Orientation::Ccw] {
            assert_eq!(Orientation::try_from(orientation.token()), Ok(orientation));
        }
        for standard in [VideoStandard::Ntsc, VideoStandard::Pal] {
            assert_eq!(VideoStandard::try_from(standard.token()), Ok(standard));
        }
        assert!(Screen::try_from("unknown").is_err());
        assert!(SettingsPage::try_from("unknown").is_err());
        assert!(Orientation::try_from("unknown").is_err());
        assert!(VideoStandard::try_from("unknown").is_err());
        assert_eq!(SettingsPage::Root.token(), "");
    }

    #[test]
    fn registry_and_error_vocabulary_have_typed_projections() {
        for page in zaparoo_app::settings::PAGES {
            // The one tile that opens a screen of its own, not a page.
            if page.id == zaparoo_app::settings::MUSIC_PAGE {
                continue;
            }
            assert!(
                SettingsPage::try_from(page.id).is_ok(),
                "unmapped page {}",
                page.id
            );
        }
        assert_eq!(
            SettingsPage::try_from(zaparoo_app::settings::CONTROLLERS_PAGE),
            Ok(SettingsPage::Controllers)
        );
        assert_eq!(
            SettingsPage::try_from(zaparoo_app::settings::PAIRED_PAGE),
            Ok(SettingsPage::PairedControllers)
        );
        for token in zaparoo_app::action_error::KINDS {
            assert_eq!(ErrorKind::try_from(token).map(ErrorKind::token), Ok(token));
        }
        // The shared error queue intentionally accepts future kinds; UI uses generic copy.
        assert_eq!(
            ErrorKind::try_from("future-kind").unwrap_or(ErrorKind::Generic),
            ErrorKind::Generic
        );
    }
}
