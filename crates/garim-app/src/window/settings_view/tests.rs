// SPDX-License-Identifier: GPL-3.0-or-later
//! The Settings list's radio rows, headless: the rows are driven by the
//! options they are given, not by a count or a position.

use super::*;
use crate::i18n::{LanguageChoice, Locale};
use crate::platform::System;
use crate::settings::AutoUpdate;
use crate::window::test_support::{
    Tree, bounds, click, each_shape, frame, frame_high, key, themed,
};
use egui::Key;
use egui::accesskit::{Role, Toggled};
use garim_core::{CoverStyle, WholeFrameFill};

use std::collections::BTreeSet;

use crate::artwork::BackgroundPicture;
use crate::window::picker_view;

/// The face-lost options with a fourth, test-only one after the option
/// that asks: it asks nothing and has no line under it.
const FOUR: &[Choice<u8>] = &[
    Choice {
        value: 0,
        label_id: "settings-face-lost-blur",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: 1,
        label_id: "settings-face-lost-cover",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: 2,
        label_id: "settings-face-lost-as-is",
        asks_first: true,
        detail_id: Some(AS_IS_DETAIL_ID),
    },
    Choice {
        value: 3,
        label_id: "settings-margin-very-generous",
        asks_first: false,
        detail_id: None,
    },
];

/// One window holding the rows of [`FOUR`], showing `current`, and every
/// option they returned.
struct Rows {
    ctx: egui::Context,
    strings: Strings,
    current: u8,
    returned: Vec<(u8, bool)>,
}

impl Rows {
    fn new(current: u8) -> Rows {
        Rows {
            ctx: themed(),
            strings: Strings::for_system(Locale::En, System::Macos),
            current,
            returned: Vec::new(),
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let id = face_lost_group();
        let picked = choice_rows(ui, &self.strings, id, FACE_LOST_ID, FOUR, self.current);
        if let Some(choice) = picked {
            self.returned.push((choice.value, choice.asks_first));
            if !choice.asks_first {
                self.current = choice.value;
            }
        }
    }

    fn pass(&mut self, events: Vec<egui::Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame(&ctx, events, |ui| self.draw(ui))
    }
}

fn radio_names(tree: &Tree) -> Vec<String> {
    let group = tree.of_role(Role::RadioGroup).expect("no group");
    group
        .children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .filter(|node| node.role() == Role::RadioButton)
        .filter_map(|node| node.label().map(str::to_owned))
        .collect()
}

#[test]
fn the_options_are_data() {
    let mut rows = Rows::new(2);
    let tree = rows.pass(Vec::new());
    let names = radio_names(&tree);
    let expected: Vec<String> = FOUR
        .iter()
        .map(|choice| rows.strings.label(choice.label_id))
        .collect();
    assert_eq!(names, expected);
    let fourth = tree.named(&expected[3]).expect("no fourth row");
    assert_eq!(fourth.toggled(), Some(Toggled::False));
    // An arrow from the option that asks reaches the fourth, which asks
    // nothing and is chosen at once.
    rows.pass(key(Key::Tab));
    let tree = rows.pass(key(Key::ArrowDown));
    assert_eq!(rows.returned, [(3, false)]);
    assert_eq!(rows.current, 3);
    let tree_after = rows.pass(Vec::new());
    let fourth = tree_after.named(&expected[3]).expect("no fourth row");
    assert_eq!(fourth.toggled(), Some(Toggled::True));
    // Back up onto the option that asks: returned, not chosen, not shown.
    rows.pass(key(Key::ArrowUp));
    assert_eq!(rows.returned, [(3, false), (2, true)]);
    assert_eq!(rows.current, 3);
    // A click on the fourth from another option asks nothing either.
    rows.current = 0;
    let at = bounds(tree.named(&expected[3]).expect("no fourth row")).center();
    let ctx = rows.ctx.clone();
    click(&ctx, at, |ui| rows.draw(ui));
    assert_eq!(rows.current, 3);
}

/// The rows are whole rows: each item's rect spans the list's width, and
/// they follow one another top to bottom in the options' order.
#[test]
fn each_option_is_a_whole_row() {
    let mut rows = Rows::new(0);
    let tree = rows.pass(Vec::new());
    let group = bounds(tree.of_role(Role::RadioGroup).expect("no group"));
    let mut above = f32::NEG_INFINITY;
    for name in radio_names(&tree) {
        let item = bounds(tree.named(&name).expect("an item"));
        assert_eq!((item.left(), item.right()), (group.left(), group.right()));
        assert!(item.height() >= tokens::size::ROW_MIN, "{name}: {item:?}");
        assert!(item.top() >= above, "{name} is out of order");
        above = item.bottom();
    }
}

/// A run that started in English with no system language reported, so
/// 시스템 언어 따르기 resolves to English too.
fn english_start() -> StartLanguage {
    StartLanguage {
        running: Locale::En,
        system: Vec::new(),
    }
}

/// One pass of the whole Settings body in `locale`, showing `user`, tall
/// enough that no row is scrolled out; its tree.
fn settings_in(locale: Locale, user: &UserSettings, start: &StartLanguage) -> Tree {
    let strings = Strings::for_system(locale, System::Macos);
    frame_high(&themed(), (2000.0, true), Vec::new(), |ui| {
        let parts = (user, None, no_fill(), true, Covering::On);
        settings_view(ui, &strings, parts, start, None);
    })
}

/// A fill section with no thumbnail, no link and no reveal.
fn no_fill() -> FillSection<'static> {
    FillSection {
        thumb: None,
        link: false,
        reveal: false,
        ring: true,
    }
}

// The 카메라 group.

fn chosen(id: &str, name: &str) -> CameraChoice {
    CameraChoice::Chosen {
        id: garim_capture::DeviceId(id.to_owned()),
        name: name.to_owned(),
    }
}

/// A list of `devices` (id, name), with the default resolved to the first.
fn listed(devices: &[(&str, &str)]) -> CameraList {
    crate::keeper::camera_list(crate::keeper::Listing {
        entries: devices
            .iter()
            .map(|(id, name)| garim_capture::Device {
                id: garim_capture::DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect(),
        default: devices
            .first()
            .map(|(id, _)| garim_capture::DeviceId((*id).to_owned())),
    })
}

/// One pass of the Settings body showing `items`, with or without the
/// note; its tree.
fn with_camera(locale: Locale, items: &CameraItems, note: bool) -> Tree {
    let strings = Strings::for_system(locale, System::Macos);
    frame_high(&themed(), (2000.0, true), Vec::new(), |ui| {
        let section = CameraSection { items, note };
        let user = UserSettings::default();
        let parts = (&user, Some(section), no_fill(), true, Covering::On);
        settings_view(ui, &strings, parts, &english_start(), None);
    })
}

#[test]
fn the_camera_group_is_drawn_first_with_its_items_and_the_stored_one_chosen() {
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::for_system(locale, System::Macos);
        let list = listed(&[("a", "Desk"), ("b", "Room")]);
        let items = camera_items(&strings, Some(&list), &chosen("b", "Room"));
        let tree = with_camera(locale, &items, false);
        // The topmost group on screen, not the first node in the tree.
        let camera = strings.label("settings-camera");
        let topmost = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::RadioGroup)
            .min_by(|a, b| bounds(a).top().total_cmp(&bounds(b).top()))
            .and_then(|node| node.label());
        assert_eq!(topmost, Some(camera.as_str()), "{locale:?}");
        let default = strings.with_camera_name("settings-camera-default-named", "Desk");
        assert_eq!(
            items_of(&tree, &camera),
            [
                (default, false),
                ("Desk".to_owned(), false),
                ("Room".to_owned(), true)
            ],
            "{locale:?}"
        );
        assert!(
            !tree
                .texts()
                .contains(&strings.label("settings-camera-note-in-use"))
        );
    }
}

#[test]
fn the_camera_note_is_drawn_only_when_asked() {
    let strings = Strings::for_system(Locale::Ko, System::Macos);
    let list = listed(&[("a", "Desk"), ("b", "Room")]);
    let items = camera_items(&strings, Some(&list), &CameraChoice::Automatic);
    let note = strings.label("settings-camera-note-in-use");
    assert!(
        with_camera(Locale::Ko, &items, true)
            .texts()
            .contains(&note)
    );
    assert!(
        !with_camera(Locale::Ko, &items, false)
            .texts()
            .contains(&note)
    );
}

/// While covering is on, no note stands under 영상에서 얼굴을 못 찾을 때,
/// whatever style is chosen: the band below the group starts at the bottom
/// of 그대로 보여주기's row, and no text lies between the two.
#[test]
fn the_face_lost_group_ends_with_its_last_row_while_covering_is_on() {
    let styles = [CoverStyle::Mask, CoverStyle::Mosaic, CoverStyle::Emoji];
    let theme = egui::Theme::Light;
    for locale in [Locale::En, Locale::Ko] {
        for style in styles {
            let user = UserSettings {
                style,
                ..UserSettings::default()
            };
            let mut screen = Screen::new(locale, user);
            screen.ctx.set_theme(theme);
            let tree = screen.pass(Vec::new());
            let row = rect_of(&tree, &screen.label("settings-face-lost-as-is"));
            let band = dividers(&tree, theme)
                .into_iter()
                .find(|band| band.top() >= row.bottom() - 0.01)
                .unwrap_or_else(|| panic!("{locale:?} {style:?}: no band below"));
            let context = format!("{locale:?} {style:?}: {row:?} {band:?}");
            assert!((band.top() - row.bottom()).abs() < 0.01, "{context}");
            let between: Vec<_> = tree
                .nodes
                .iter()
                .filter(|node| {
                    let top = bounds(node).top();
                    top >= row.bottom() - 0.01 && top < band.bottom()
                })
                .filter_map(|node| node.label().or(node.value()))
                .collect();
            assert!(between.is_empty(), "{context}: {between:?}");
        }
    }
}

/// Without a section there is no camera group at all.
#[test]
fn no_camera_section_draws_no_camera_group() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let tree = settings_in(Locale::En, &UserSettings::default(), &english_start());
    let camera = strings.label("settings-camera");
    let found = tree
        .nodes
        .iter()
        .any(|node| node.role() == Role::RadioGroup && node.label() == Some(camera.as_str()));
    assert!(!found);
}

/// An absent chosen camera is listed last, under its stored name, chosen.
#[test]
fn an_absent_camera_is_drawn_last_and_chosen() {
    let strings = Strings::for_system(Locale::Ko, System::Macos);
    let items = camera_items(&strings, None, &chosen("z", "Old cam"));
    let tree = with_camera(Locale::Ko, &items, false);
    let camera = strings.label("settings-camera");
    assert_eq!(
        items_of(&tree, &camera),
        [
            ("기본 카메라".to_owned(), false),
            ("Old cam · 연결되지 않음".to_owned(), true)
        ]
    );
}

/// The items of the radio group named `group`, in order: each name and
/// whether it is chosen.
fn items_of(tree: &Tree, group: &str) -> Vec<(String, bool)> {
    let node = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioGroup && node.label() == Some(group))
        .unwrap_or_else(|| panic!("no group {group}"));
    node.children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .map(|node| {
            let name = node.label().unwrap_or_default().to_owned();
            (name, node.toggled() == Some(Toggled::True))
        })
        .collect()
}

fn names_of(tree: &Tree, group: &str) -> Vec<String> {
    items_of(tree, group)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn the_language_group_lists_system_then_each_language_by_its_own_name() {
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::for_system(locale, System::Macos);
        let tree = settings_in(locale, &UserSettings::default(), &english_start());
        let names = names_of(&tree, &strings.label("settings-language"));
        let follow = strings.label("settings-language-system");
        assert_eq!(names, [follow.as_str(), "English", "한국어"], "{locale:?}");
    }
    // The follow row is in the window's language; the two names are not.
    let english = Strings::for_system(Locale::En, System::Macos);
    let korean = Strings::for_system(Locale::Ko, System::Macos);
    assert_eq!(
        english.label("settings-language-system"),
        "Follow the system language"
    );
    assert_eq!(
        korean.label("settings-language-system"),
        "시스템 언어 따르기"
    );
}

/// The options are the stored type's values, which have no pseudo locale,
/// and the list holds those three only, in every window language.
#[test]
fn language_row_lists_no_pseudo_locale() {
    let values: Vec<LanguageChoice> = LANGUAGES.iter().map(|choice| choice.value).collect();
    assert_eq!(
        values,
        [
            LanguageChoice::System,
            LanguageChoice::En,
            LanguageChoice::Ko
        ]
    );
    for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
        let strings = Strings::for_system(locale, System::Macos);
        let tree = settings_in(locale, &UserSettings::default(), &english_start());
        let names = names_of(&tree, &strings.label("settings-language"));
        let expected: Vec<String> = LANGUAGES
            .iter()
            .map(|choice| strings.label(choice.label_id))
            .collect();
        assert_eq!(names, expected, "{locale:?}");
        for name in &names {
            let lower = name.to_lowercase();
            assert!(!lower.contains("xa") && !lower.contains("pseudo"), "{name}");
        }
    }
}

#[test]
fn the_language_group_shows_the_stored_choice() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let all = [
        LanguageChoice::System,
        LanguageChoice::En,
        LanguageChoice::Ko,
    ];
    for (index, stored) in all.into_iter().enumerate() {
        let user = UserSettings {
            language: stored,
            ..UserSettings::default()
        };
        let tree = settings_in(Locale::En, &user, &english_start());
        let chosen: Vec<bool> = items_of(&tree, &strings.label("settings-language"))
            .into_iter()
            .map(|(_, on)| on)
            .collect();
        let expected: Vec<bool> = (0..3).map(|at| at == index).collect();
        assert_eq!(chosen, expected, "{stored:?}");
    }
}

/// The note under the group follows the stored choice against the locale
/// of this run, with the system's languages kept from the start.
#[test]
fn the_language_note_shows_only_when_the_next_start_differs() {
    let strings = Strings::for_system(Locale::Ko, System::Macos);
    let note = strings.label("settings-language-note");
    let korean_system = StartLanguage {
        running: Locale::Ko,
        system: vec!["ko-KR".to_owned()],
    };
    for (stored, shown) in [
        (LanguageChoice::System, false),
        (LanguageChoice::Ko, false),
        (LanguageChoice::En, true),
    ] {
        let user = UserSettings {
            language: stored,
            ..UserSettings::default()
        };
        let tree = settings_in(Locale::Ko, &user, &korean_system);
        assert_eq!(tree.texts().contains(&note), shown, "{stored:?}");
    }
}

/// The note for a run whose locale is not the system's own: a stored
/// language decided this run, so following the system changes it.
#[test]
fn the_language_note_follows_the_system_list_against_the_running_locale() {
    let cases = [
        // A Korean system, running English (a stored `en`).
        (Locale::En, "ko-KR", LanguageChoice::System, true),
        (Locale::En, "ko-KR", LanguageChoice::En, false),
        (Locale::En, "ko-KR", LanguageChoice::Ko, true),
        // An English system, running Korean (a stored `ko`).
        (Locale::Ko, "en-US", LanguageChoice::System, true),
        (Locale::Ko, "en-US", LanguageChoice::Ko, false),
        // An unshipped system language falls back to English.
        (Locale::En, "fr-FR", LanguageChoice::System, false),
    ];
    for (running, system, stored, shown) in cases {
        let start = StartLanguage {
            running,
            system: vec![system.to_owned()],
        };
        let user = UserSettings {
            language: stored,
            ..UserSettings::default()
        };
        let note = Strings::for_system(running, System::Macos).label("settings-language-note");
        let tree = settings_in(running, &user, &start);
        let context = format!("{running:?} {system} {stored:?}");
        assert_eq!(tree.texts().contains(&note), shown, "{context}");
    }
}

// 자동 업데이트 (ADR-0029).

/// Whether `tree` holds the radio group named `group`.
fn has_group(tree: &Tree, group: &str) -> bool {
    tree.nodes
        .iter()
        .any(|node| node.role() == Role::RadioGroup && node.label() == Some(group))
}

/// The group is drawn exactly when the caller says the system offers the
/// check, with 켜기 and 끄기 in that order and the stored one chosen.
#[test]
fn the_auto_update_group_is_drawn_only_when_offered() {
    for locale in [Locale::En, Locale::Ko] {
        for (offered, stored) in [
            (true, AutoUpdate::On),
            (true, AutoUpdate::Off),
            (false, AutoUpdate::On),
        ] {
            let user = UserSettings {
                auto_update: stored,
                ..UserSettings::default()
            };
            let mut screen = Screen::new(locale, user);
            screen.auto_update = offered;
            let tree = screen.pass(Vec::new());
            let group = screen.label("settings-auto-update");
            assert_eq!(has_group(&tree, &group), offered, "{locale:?} {offered}");
            if offered {
                let on = (
                    screen.label("settings-auto-update-on"),
                    stored == AutoUpdate::On,
                );
                let off = (
                    screen.label("settings-auto-update-off"),
                    stored == AutoUpdate::Off,
                );
                assert_eq!(items_of(&tree, &group), [on, off], "{locale:?}");
            }
        }
    }
}

/// A click on 끄기 returns the settings with the setting off and nothing
/// else changed; 켜기 turns it back on.
#[test]
fn choosing_off_writes_the_setting() {
    for locale in [Locale::En, Locale::Ko] {
        let mut screen = Screen::new(locale, UserSettings::default());
        let tree = screen.pass(Vec::new());
        let off = screen.label("settings-auto-update-off");
        let (outputs, _) = screen.click(rect_of(&tree, &off).center());
        let expected = UserSettings {
            auto_update: AutoUpdate::Off,
            ..UserSettings::default()
        };
        assert_eq!(outputs[1].chosen, Some(expected), "{locale:?}");
        assert_eq!(screen.user, expected, "{locale:?}");
        let tree = screen.pass(Vec::new());
        let on = screen.label("settings-auto-update-on");
        screen.click(rect_of(&tree, &on).center());
        assert_eq!(screen.user, UserSettings::default(), "{locale:?}");
    }
}

/// The group stands after 언어 and its note, before 가림 정보.
#[test]
fn the_auto_update_group_sits_after_the_language_group() {
    for locale in [Locale::En, Locale::Ko] {
        let user = UserSettings {
            language: LanguageChoice::Ko,
            ..UserSettings::default()
        };
        let mut screen = Screen::new(locale, user);
        let tree = screen.pass(Vec::new());
        let note = screen.label("settings-language-note");
        let note = bounds(showing(&tree, &note).expect("the language note"));
        let language = rect_of(&tree, &screen.label("settings-language"));
        let group = rect_of(&tree, &screen.label("settings-auto-update"));
        let about = rect_of(&tree, &screen.label("settings-about"));
        assert!(language.bottom() <= group.top(), "{locale:?}");
        assert!(note.bottom() <= group.top(), "{locale:?}: under the note");
        assert!(group.bottom() <= about.top(), "{locale:?}: above 가림 정보");
    }
}

// 가릴 화면: the fill block under 화면 전체를 가리기, and its picture line.

/// A Settings screen whose choices are stored at once, as the App's
/// `take_settings` stores them (그대로 보여주기's question aside), tall
/// enough that nothing scrolls; the last pass's output.
struct Screen {
    ctx: egui::Context,
    strings: Strings,
    user: UserSettings,
    thumb: Option<egui::TextureHandle>,
    link: bool,
    /// Whether the link draws its focus ring while focused.
    ring: bool,
    /// Whether the 자동 업데이트 group is drawn (macOS's answer).
    auto_update: bool,
    /// Covering as the App holds it.
    covering: Covering,
    out: SettingsOutput,
}

impl Screen {
    fn new(locale: Locale, user: UserSettings) -> Screen {
        Screen {
            ctx: themed(),
            strings: Strings::for_system(locale, System::Macos),
            user,
            thumb: None,
            link: true,
            ring: true,
            auto_update: true,
            covering: Covering::On,
            out: SettingsOutput::default(),
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let fill = FillSection {
            thumb: self.thumb.as_ref(),
            link: self.link,
            reveal: false,
            ring: self.ring,
        };
        let parts = (&self.user, None, fill, self.auto_update, self.covering);
        self.out = settings_view(ui, &self.strings, parts, &english_start(), None);
        if let Some(next) = self.out.chosen {
            self.user = next;
        }
    }

    fn pass(&mut self, events: Vec<egui::Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame_high(&ctx, (2000.0, true), events, |ui| self.draw(ui))
    }

    /// A click at `at`: the move, the press and the release in three
    /// passes; the outputs of the press and the release, and the last tree.
    fn click(&mut self, at: egui::Pos2) -> (Vec<SettingsOutput>, Tree) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(at)]);
        self.pass(vec![button(true)]);
        let pressed = self.out;
        let tree = self.pass(vec![button(false)]);
        (vec![pressed, self.out], tree)
    }

    /// A pass with nothing, the list drawn at most `width` wide.
    fn pass_within(&mut self, width: f32) -> Tree {
        let ctx = self.ctx.clone();
        frame_high(&ctx, (2000.0, true), Vec::new(), |ui| {
            ui.set_max_width(width);
            self.draw(ui);
        })
    }

    fn label(&self, id: &str) -> String {
        self.strings.label(id)
    }

    /// The label of the node with the keyboard focus after a Tab and a
    /// pass with nothing.
    fn tab(&mut self) -> Option<String> {
        self.pass(key(Key::Tab));
        let tree = self.pass(Vec::new());
        tree.focus.and_then(|node| node.label().map(str::to_owned))
    }
}

/// 화면 전체를 가리기 chosen, with `fill`.
fn covering(fill: WholeFrameFill) -> UserSettings {
    UserSettings {
        face_lost: FaceLost::Cover,
        face_lost_fill: fill,
        ..UserSettings::default()
    }
}

fn fill_group_shown(tree: &Tree, strings: &Strings) -> bool {
    let label = strings.label(FILL_ID);
    tree.nodes
        .iter()
        .any(|node| node.role() == Role::RadioGroup && node.label() == Some(label.as_str()))
}

#[test]
fn the_fill_rows_show_only_under_the_whole_frame_cover() {
    for choice in FACE_LOST {
        let user = UserSettings {
            face_lost: choice.value,
            ..UserSettings::default()
        };
        let mut screen = Screen::new(Locale::Ko, user);
        let tree = screen.pass(Vec::new());
        let expected = choice.value == FaceLost::Cover;
        assert_eq!(
            fill_group_shown(&tree, &screen.strings),
            expected,
            "{:?}",
            choice.value
        );
    }
}

/// The face-lost group drawn in `locale` with the default choice and with
/// 화면 전체를 가리기 chosen (its fill block open), each with its tree.
fn face_lost_screens(locale: Locale) -> [(Screen, Tree); 2] {
    [UserSettings::default(), covering(WholeFrameFill::Solid)].map(|user| {
        let mut screen = Screen::new(locale, user);
        let tree = screen.pass(Vec::new());
        (screen, tree)
    })
}

/// Every option of 영상에서 얼굴을 못 찾을 때 has a line under its name, and
/// the line as painted in the window takes one or two rows.
#[test]
fn every_face_lost_option_has_a_line_of_at_most_two_rows() {
    for locale in [Locale::Ko, Locale::En] {
        for (screen, tree) in face_lost_screens(locale) {
            let open = screen.user.face_lost;
            for choice in FACE_LOST {
                let id = choice
                    .detail_id
                    .unwrap_or_else(|| panic!("{:?}", choice.value));
                let line = screen.label(id);
                let painted = crate::window::test_support::painted_texts(&tree, &line);
                let [galley] = &painted[..] else {
                    panic!("{locale:?} {open:?}: {id} painted {} times", painted.len());
                };
                let rows = galley.galley.rows.len();
                assert!((1..=2).contains(&rows), "{locale:?} {open:?} {id}: {rows}");
            }
        }
    }
}

/// Each option's node carries its line as its description; every line
/// differs from its option's name and from the other options' lines.
#[test]
fn every_face_lost_option_reads_its_line_as_its_description() {
    for locale in [Locale::Ko, Locale::En] {
        let [(screen, tree), _] = face_lost_screens(locale);
        let mut lines = BTreeSet::new();
        for choice in FACE_LOST {
            let id = choice
                .detail_id
                .unwrap_or_else(|| panic!("{:?}", choice.value));
            let line = screen.label(id);
            let name = screen.label(choice.label_id);
            let node = tree.named(&name).unwrap_or_else(|| panic!("no {name}"));
            assert_eq!(node.description(), Some(line.as_str()), "{locale:?}");
            assert_ne!(line, name, "{locale:?}");
            assert!(lines.insert(line), "{locale:?}: {id} repeats a line");
        }
    }
}

/// With 화면 전체를 가리기 chosen, the 가릴 화면 block (its group's bounds and
/// its painted header) starts at or below the end of the cover row's line,
/// in both languages: the block is placed under the whole row, not under
/// its name alone.
#[test]
fn the_fill_block_starts_below_the_cover_rows_line() {
    for locale in [Locale::Ko, Locale::En] {
        let [_, (screen, tree)] = face_lost_screens(locale);
        let line = screen.label("settings-cover-detail");
        let painted = crate::window::test_support::painted_texts(&tree, &line);
        let [detail] = &painted[..] else {
            panic!(
                "{locale:?}: the cover's line painted {} times",
                painted.len()
            );
        };
        let line_bottom = detail.pos.y + detail.galley.size().y;
        let header = screen.label(FILL_ID);
        let group = tree
            .nodes
            .iter()
            .find(|node| node.role() == Role::RadioGroup && node.label() == Some(header.as_str()))
            .expect("the fill group");
        let painted = crate::window::test_support::painted_texts(&tree, &header);
        let [heading] = &painted[..] else {
            panic!("{locale:?}: {header} painted {} times", painted.len());
        };
        let top = bounds(group).top().min(heading.pos.y);
        assert!(
            top >= line_bottom,
            "{locale:?}: block {top}, line ends {line_bottom}"
        );
    }
}

/// The bounds of the node named `name`.
fn rect_of(tree: &Tree, name: &str) -> Rect {
    bounds(tree.named(name).unwrap_or_else(|| panic!("no {name}")))
}

#[test]
fn the_fill_rows_sit_between_the_cover_and_freeze_rows_and_are_indented() {
    for fill in [WholeFrameFill::Solid, WholeFrameFill::Image] {
        let mut screen = Screen::new(Locale::En, covering(fill));
        let tree = screen.pass(Vec::new());
        let cover = rect_of(&tree, &screen.label("settings-face-lost-cover"));
        let freeze = rect_of(&tree, &screen.label("settings-face-lost-freeze"));
        let solid = rect_of(&tree, &screen.label(FILL[0].label_id));
        let image = rect_of(&tree, &screen.label(FILL[1].label_id));
        assert!(solid.top() >= cover.bottom(), "{fill:?}");
        assert!(image.top() >= solid.bottom(), "{fill:?}");
        assert!(image.bottom() <= freeze.top(), "{fill:?}");
        for row in [solid, image] {
            assert_eq!(row.left(), cover.left() + space::X4, "{fill:?}");
            assert_eq!(row.right(), cover.right(), "{fill:?}");
        }
    }
}

#[test]
fn the_fill_defaults_to_solid() {
    let mut screen = Screen::new(Locale::Ko, covering(WholeFrameFill::default()));
    let tree = screen.pass(Vec::new());
    let items = items_of(&tree, &screen.label(FILL_ID));
    assert_eq!(
        items,
        [("단색".to_owned(), true), ("이미지".to_owned(), false)]
    );
}

#[test]
fn choosing_image_reports_the_fill() {
    let mut screen = Screen::new(Locale::En, covering(WholeFrameFill::Solid));
    let tree = screen.pass(Vec::new());
    let image = rect_of(&tree, &screen.label(FILL[1].label_id));
    let before = screen.user;
    let (outs, _) = screen.click(image.center());
    let chosen = outs.iter().find_map(|out| out.chosen).expect("no choice");
    assert_eq!(
        chosen,
        UserSettings {
            face_lost_fill: WholeFrameFill::Image,
            ..before
        }
    );
}

/// The node that shows `text`: a label node carries it as its value, the
/// others as their name.
fn showing<'t>(tree: &'t Tree, text: &str) -> Option<&'t egui::accesskit::Node> {
    tree.nodes
        .iter()
        .find(|node| node.label() == Some(text) || node.value() == Some(text))
}

/// The name of `picture` in `strings`, as the picker names its tile.
fn picture_name(strings: &Strings, picture: BackgroundPicture) -> String {
    let index = BackgroundPicture::ALL
        .iter()
        .position(|p| *p == picture)
        .expect("one of ALL");
    strings.label(picker_view::PICTURE_IDS[index])
}

#[test]
fn the_picture_line_shows_only_while_the_fill_is_image() {
    for (fill, shown) in [
        (WholeFrameFill::Solid, false),
        (WholeFrameFill::Image, true),
    ] {
        let mut screen = Screen::new(Locale::En, covering(fill));
        let tree = screen.pass(Vec::new());
        let name = picture_name(&screen.strings, screen.user.background_picture);
        let link = screen.label(CHANGE_PICTURE_ID);
        assert_eq!(showing(&tree, &name).is_some(), shown, "{fill:?}");
        assert_eq!(tree.named(&link).is_some(), shown, "{fill:?}");
    }
}

#[test]
fn the_picture_line_names_the_chosen_picture() {
    for locale in [Locale::En, Locale::Ko] {
        for picture in BackgroundPicture::ALL {
            let user = UserSettings {
                background_picture: picture,
                ..covering(WholeFrameFill::Image)
            };
            let mut screen = Screen::new(locale, user);
            let tree = screen.pass(Vec::new());
            let name = picture_name(&screen.strings, picture);
            let node = showing(&tree, &name);
            assert_eq!(
                node.map(|node| node.role()),
                Some(Role::Label),
                "{picture:?}"
            );
            let others = BackgroundPicture::ALL.into_iter().filter(|p| *p != picture);
            for other in others {
                let other = picture_name(&screen.strings, other);
                assert!(showing(&tree, &other).is_none(), "{picture:?}: {other}");
            }
        }
    }
}

/// The painted rects of the picture's size, with their texture.
fn pictures_painted(tree: &Tree) -> Vec<egui::epaint::RectShape> {
    let size = picture_size();
    let mut found = Vec::new();
    crate::window::test_support::each_shape(tree, &mut |shape| {
        if let egui::Shape::Rect(rect) = shape
            && (rect.rect.size() - size).length() < 0.01
        {
            found.push(rect.clone());
        }
    });
    found
}

#[test]
fn the_picture_line_draws_the_thumbnail_it_is_given_and_a_placeholder_without_one() {
    let mut screen = Screen::new(Locale::En, covering(WholeFrameFill::Image));
    let tree = screen.pass(Vec::new());
    let palette = tokens::palette(screen.ctx.theme());
    let [placeholder] = &pictures_painted(&tree)[..] else {
        panic!("not one placeholder: {:?}", pictures_painted(&tree));
    };
    assert_eq!(placeholder.fill, palette.bg_neutral_weak_alpha.color32());
    assert_eq!(placeholder.fill_texture_id(), egui::TextureId::default());
    assert_eq!(picture_size(), vec2(135.0, 76.0));
    let image = egui::ColorImage::filled([4, 4], Color32::RED);
    let texture = screen
        .ctx
        .load_texture("test-thumb", image, egui::TextureOptions::LINEAR);
    let id = texture.id();
    screen.thumb = Some(texture);
    let tree = screen.pass(Vec::new());
    let [picture] = &pictures_painted(&tree)[..] else {
        panic!("not one picture: {:?}", pictures_painted(&tree));
    };
    assert_eq!(picture.fill_texture_id(), id);
    assert_eq!(picture.corner_radius, CornerRadius::same(radius::R2 as u8));
}

#[test]
fn the_link_is_offered_only_when_told() {
    for link in [false, true] {
        let mut screen = Screen::new(Locale::En, covering(WholeFrameFill::Image));
        screen.link = link;
        let tree = screen.pass(Vec::new());
        let name = screen.label(CHANGE_PICTURE_ID);
        let node = tree.named(&name);
        assert_eq!(node.is_some(), link, "{link}");
        // The picture's name is shown either way.
        let picture = picture_name(&screen.strings, screen.user.background_picture);
        assert!(showing(&tree, &picture).is_some(), "{link}");
    }
}

#[test]
fn the_link_is_a_link_with_the_chevron() {
    let mut screen = Screen::new(Locale::En, covering(WholeFrameFill::Image));
    let tree = screen.pass(Vec::new());
    let node = tree
        .named(&screen.label(CHANGE_PICTURE_ID))
        .expect("a link");
    assert_eq!(node.role(), Role::Link);
    let link = bounds(node);
    let mut chevrons = 0;
    crate::window::test_support::each_shape(&tree, &mut |shape| {
        if let egui::Shape::Path(path) = shape
            && path.points.len() == 3
            && path.points.iter().all(|point| link.contains(*point))
        {
            chevrons += 1;
        }
    });
    assert_eq!(chevrons, 1);
}

#[test]
fn the_thumbnail_is_no_control() {
    let mut screen = Screen::new(Locale::En, covering(WholeFrameFill::Image));
    let tree = screen.pass(Vec::new());
    let [picture] = &pictures_painted(&tree)[..] else {
        panic!("not one picture");
    };
    let before = screen.user;
    let (outs, tree) = screen.click(picture.rect.center());
    assert!(
        outs.iter().all(|out| *out == SettingsOutput::default()),
        "{outs:?}"
    );
    assert_eq!(screen.user, before);
    // The rows' one link and 가림 정보: nothing else is a link.
    let links: BTreeSet<_> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::Link)
        .filter_map(|node| node.label().map(str::to_owned))
        .collect();
    assert_eq!(
        links,
        BTreeSet::from([screen.label(CHANGE_PICTURE_ID), screen.label(ABOUT_ID)])
    );
    // Nothing focusable or clickable lies over the picture.
    let over: Vec<_> = tree
        .nodes
        .iter()
        .filter(|node| bounds(node).contains(picture.rect.center()))
        .filter(|node| node.role() != Role::RadioGroup)
        .filter(|node| node.supports_action(egui::accesskit::Action::Click))
        .collect();
    assert!(over.is_empty(), "{over:?}");
}

/// The picture line as drawn for `picture` in `locale`: the line's rect,
/// the picture's, the link's, the name's node bounds and its painted
/// galley's row count and whether it was cut.
struct LineDrawn {
    line: Rect,
    picture: Rect,
    link: Rect,
    name: Rect,
    rows: usize,
    elided: bool,
}

fn line_drawn(locale: Locale, picture: BackgroundPicture) -> LineDrawn {
    let user = UserSettings {
        background_picture: picture,
        ..covering(WholeFrameFill::Image)
    };
    let mut screen = Screen::new(locale, user);
    let tree = screen.pass(Vec::new());
    let name = picture_name(&screen.strings, picture);
    let [shown] = &pictures_painted(&tree)[..] else {
        panic!("not one picture");
    };
    let cover = rect_of(&tree, &screen.label("settings-face-lost-cover"));
    let line = Rect::from_min_max(
        pos2(cover.left() + space::X4, shown.rect.top() - space::X2),
        pos2(cover.right(), shown.rect.bottom() + space::X2),
    );
    let [galley] = &crate::window::test_support::painted_texts(&tree, &name)[..] else {
        panic!("{name} not painted once");
    };
    LineDrawn {
        line,
        picture: shown.rect,
        link: rect_of(&tree, &screen.label(CHANGE_PICTURE_ID)),
        name: bounds(showing(&tree, &name).expect("the name")),
        rows: galley.galley.rows.len(),
        elided: galley.galley.elided,
    }
}

/// Every picture's name in both languages, in the window's first width:
/// at most two lines, never cut, inside the line and clear of the picture
/// and of the link.
#[test]
fn the_picture_lines_name_fits_in_two_lines_in_both_languages() {
    for locale in [Locale::En, Locale::Ko] {
        for picture in BackgroundPicture::ALL {
            let drawn = line_drawn(locale, picture);
            let context = format!(
                "{locale:?} {picture:?}: {} rows, name {:?}, link {:?}, line {:?}",
                drawn.rows, drawn.name, drawn.link, drawn.line
            );
            assert!(drawn.rows <= 2, "{context}");
            assert!(!drawn.elided, "the name is cut: {context}");
            assert!(drawn.line.contains_rect(drawn.name), "{context}");
            assert!(drawn.name.left() >= drawn.picture.right(), "{context}");
            assert!(drawn.name.right() <= drawn.link.left(), "{context}");
        }
    }
}

/// A name that takes one line (Korean's longest) is centred in the line.
#[test]
fn a_one_line_name_is_centred() {
    let widest = BackgroundPicture::ALL
        .into_iter()
        .map(|picture| line_drawn(Locale::Ko, picture))
        .max_by(|a, b| a.name.width().total_cmp(&b.name.width()))
        .expect("pictures");
    assert_eq!(widest.rows, 1);
    let off = (widest.name.center().y - widest.line.center().y).abs();
    assert!(off < 0.5, "{off}");
}

/// A name that takes two lines is centred as a block, left-aligned beside
/// the picture.
#[test]
fn a_two_line_name_is_centred_as_a_block() {
    let two = BackgroundPicture::ALL
        .into_iter()
        .map(|picture| line_drawn(Locale::En, picture))
        .find(|drawn| drawn.rows == 2)
        .expect("one English name wraps");
    let off = (two.name.center().y - two.line.center().y).abs();
    assert!(off < 0.5, "{off}");
    assert_eq!(two.name.left(), two.picture.right() + space::X3);
}

/// The labels of the nodes the keyboard focus lands on over `tabs` Tabs.
fn tab_order(user: UserSettings, tabs: usize) -> (Screen, Vec<Option<String>>) {
    let mut screen = Screen::new(Locale::En, user);
    screen.pass(Vec::new());
    let order = (0..tabs).map(|_| screen.tab()).collect();
    (screen, order)
}

#[test]
fn the_face_lost_group_stays_one_tab_stop() {
    let (screen, order) = tab_order(covering(WholeFrameFill::Solid), 2);
    assert_eq!(order[0], Some(screen.label(FACE_LOST_ID)));
    assert_ne!(order[1], Some(screen.label(FACE_LOST_ID)));
}

#[test]
fn the_fill_group_follows_the_face_lost_group_in_tab_order() {
    let (screen, order) = tab_order(covering(WholeFrameFill::Solid), 3);
    let expected = [FACE_LOST_ID, FILL_ID, MARGIN_ID].map(|id| Some(screen.label(id)));
    assert_eq!(order, expected);
}

#[test]
fn the_fill_link_follows_the_fill_group_in_tab_order() {
    let (screen, order) = tab_order(covering(WholeFrameFill::Image), 4);
    let expected = [
        screen.label(FACE_LOST_ID),
        screen.label(FILL_ID),
        screen.label(CHANGE_PICTURE_ID),
        screen.label(MARGIN_ID),
    ]
    .map(Some);
    assert_eq!(order, expected);
}

/// The focused picture link draws its ring only when the caller says so.
#[test]
fn the_focused_fill_link_draws_its_ring_only_when_told() {
    let (mut screen, order) = tab_order(covering(WholeFrameFill::Image), 3);
    let link = screen.label(CHANGE_PICTURE_ID);
    assert_eq!(order[2].as_ref(), Some(&link));
    let ring = tokens::palette(egui::Theme::Light)
        .stroke_focus_ring
        .color32();
    let ringed = |tree: &Tree| {
        let node = tree.named(&link).expect("no link");
        let area = bounds(node);
        let mut found = false;
        each_shape(tree, &mut |shape| {
            if let egui::Shape::Rect(shape) = shape
                && shape.stroke.color == ring
                && shape.rect.contains_rect(area)
            {
                found = true;
            }
        });
        found
    };
    let tree = screen.pass(Vec::new());
    assert!(ringed(&tree), "no ring when told to draw it");
    screen.ring = false;
    let tree = screen.pass(Vec::new());
    assert_eq!(
        tree.focus.as_ref().and_then(|node| node.label()),
        Some(link.as_str())
    );
    assert!(!ringed(&tree), "a ring when told not to");
}

#[test]
fn arrows_cross_the_fill_rows_from_the_cover_to_freeze() {
    let (mut screen, _) = tab_order(covering(WholeFrameFill::Image), 1);
    screen.pass(key(Key::ArrowDown));
    assert_eq!(screen.user.face_lost, FaceLost::Freeze);
    assert_eq!(screen.user.face_lost_fill, WholeFrameFill::Image);
}

#[test]
fn arrows_in_the_fill_group_change_only_the_fill() {
    let (mut screen, order) = tab_order(covering(WholeFrameFill::Solid), 2);
    assert_eq!(order[1], Some(screen.label(FILL_ID)));
    screen.pass(key(Key::ArrowDown));
    assert_eq!(screen.user.face_lost, FaceLost::Cover);
    assert_eq!(screen.user.face_lost_fill, WholeFrameFill::Image);
}

#[test]
fn the_fill_group_has_its_own_label() {
    for locale in [Locale::En, Locale::Ko] {
        let mut screen = Screen::new(locale, covering(WholeFrameFill::Solid));
        let tree = screen.pass(Vec::new());
        let names = names_of(&tree, &screen.label(FILL_ID));
        let expected: Vec<String> = FILL
            .iter()
            .map(|choice| screen.label(choice.label_id))
            .collect();
        assert_eq!(names, expected, "{locale:?}");
    }
}

#[test]
fn a_click_on_a_fill_row_moves_the_focus_off_the_face_lost_group() {
    let (mut screen, order) = tab_order(covering(WholeFrameFill::Solid), 1);
    assert_eq!(order[0], Some(screen.label(FACE_LOST_ID)));
    let tree = screen.pass(Vec::new());
    let image = rect_of(&tree, &screen.label(FILL[1].label_id));
    screen.click(image.center());
    screen.pass(Vec::new());
    let focused = screen.ctx.memory(|memory| memory.focused());
    assert_ne!(focused, Some(face_lost_group()));
    assert_eq!(screen.user.face_lost_fill, WholeFrameFill::Image);
    // The next Down changes nothing of the face-lost choice.
    screen.pass(key(Key::ArrowDown));
    assert_eq!(screen.user.face_lost, FaceLost::Cover);
}

/// The face-lost group's bounds and its items' rects, by name.
fn face_lost_rects(tree: &Tree, strings: &Strings) -> Vec<(String, Rect)> {
    let label = strings.label(FACE_LOST_ID);
    let group = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioGroup && node.label() == Some(label.as_str()))
        .expect("the face-lost group");
    let mut rects = vec![(label.clone(), bounds(group))];
    for name in names_of(tree, &label) {
        rects.push((name.clone(), rect_of(tree, &name)));
    }
    rects
}

/// A list width at which the 가릴 화면 header wraps in both languages.
const NARROW: f32 = 80.0;

/// The gap under 화면 전체를 가리기 is as tall as the block drawn in it:
/// 마지막 장면에서 멈추기 starts where the 이미지 row ends, or the picture
/// line under it; in both languages, at the window's width and at one where
/// the block's header wraps.
#[test]
fn the_fill_block_fills_its_gap_exactly() {
    let image_choice = FILL
        .iter()
        .find(|choice| choice.value == WholeFrameFill::Image)
        .expect("FILL offers 이미지");
    let last = FILL.last().expect("FILL is not empty");
    assert_eq!(
        last.value,
        WholeFrameFill::Image,
        "이미지 is the block's last row"
    );
    for locale in [Locale::En, Locale::Ko] {
        for width in [size::WINDOW_WIDTH, NARROW] {
            for fill in [WholeFrameFill::Solid, WholeFrameFill::Image] {
                let mut screen = Screen::new(locale, covering(fill));
                let tree = screen.pass_within(width);
                let image = rect_of(&tree, &screen.label(image_choice.label_id));
                let freeze = rect_of(&tree, &screen.label("settings-face-lost-freeze"));
                let line = if fill == WholeFrameFill::Image {
                    2.0 * size::ROW_MIN
                } else {
                    0.0
                };
                let context = format!("{locale:?} {width} {fill:?}: {image:?} {freeze:?}");
                assert!(
                    (freeze.top() - (image.bottom() + line)).abs() < 0.01,
                    "{context}"
                );
                let header = screen.label(FILL_ID);
                let painted = crate::window::test_support::painted_texts(&tree, &header);
                let [galley] = &painted[..] else {
                    panic!("{header} not painted once: {context}");
                };
                let wraps = galley.galley.rows.len() > 1;
                assert_eq!(wraps, width == NARROW, "{context}");
            }
        }
    }
}

/// While covering is off the face-lost rows say, in one note under them,
/// that the setting is not used then; they stay editable. While covering
/// is on the note is not shown.
#[test]
fn the_face_lost_rows_say_they_are_unused_while_covering_is_off() {
    for locale in [Locale::En, Locale::Ko] {
        let mut screen = Screen::new(locale, UserSettings::default());
        let note = screen.strings.label("settings-face-lost-off-note");
        let tree = screen.pass(Vec::new());
        assert!(!tree.texts().contains(&note), "{locale:?}: shown while on");
        screen.covering = Covering::Off;
        let tree = screen.pass(Vec::new());
        let shown: Vec<_> = tree
            .nodes
            .iter()
            // The label's node, not the text run egui adds under it.
            .filter(|node| node.role() == Role::Label && node.value() == Some(note.as_str()))
            .collect();
        let [node] = shown[..] else {
            panic!("{locale:?}: the note shown {} times", shown.len());
        };
        let face_lost = screen.strings.label(FACE_LOST_ID);
        let margin = screen.strings.label(MARGIN_ID);
        let group = |name: &str| bounds(tree.named(name).expect("a group"));
        let at = bounds(node);
        assert!(at.top() >= group(&face_lost).bottom(), "{locale:?}: {at:?}");
        assert!(at.bottom() <= group(&margin).top(), "{locale:?}: {at:?}");
        // Still editable: a click chooses.
        let freeze = screen.strings.label("settings-face-lost-freeze");
        let row = tree.named(&freeze).expect("the freeze row");
        assert!(!row.is_disabled(), "{locale:?}");
        screen.click(bounds(row).center());
        assert_eq!(screen.user.face_lost, FaceLost::Freeze, "{locale:?}");
    }
}

#[test]
fn without_the_cover_the_block_is_exactly_as_before() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    for choice in FACE_LOST.iter().filter(|c| c.value != FaceLost::Cover) {
        let user = UserSettings {
            face_lost: choice.value,
            face_lost_fill: WholeFrameFill::Image,
            ..UserSettings::default()
        };
        let tree = settings_in(Locale::En, &user, &english_start());
        let plain = frame_high(&themed(), (2000.0, true), Vec::new(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("garim-settings-list")
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let id = face_lost_group();
                    choice_rows(ui, &strings, id, FACE_LOST_ID, FACE_LOST, choice.value);
                });
        });
        assert_eq!(
            face_lost_rects(&tree, &strings),
            face_lost_rects(&plain, &strings),
            "{:?}",
            choice.value
        );
    }
}

// The lines between the groups.

/// The parts of Settings that are not always shown: the camera section
/// (whether it has rows, whether its note stands), the 언어 note, the
/// 자동 업데이트 group, and covering, off of which the face-lost group
/// ends with its note.
#[derive(Clone, Copy, Debug)]
struct Optional {
    camera: Option<(bool, bool)>,
    language_note: bool,
    auto_update: bool,
    covering: Covering,
}

/// Every group shown, each with its note, and the 가릴 화면 block; covering
/// on.
const EVERYTHING: Optional = Optional {
    camera: Some((true, true)),
    language_note: true,
    auto_update: true,
    covering: Covering::On,
};

/// One pass of the whole Settings body in `locale` showing `optional`,
/// with 화면 전체를 가리기 and its picture stored, tall enough that nothing
/// scrolls; its tree and its strings.
fn whole_settings(
    ctx: &egui::Context,
    locale: Locale,
    optional: Optional,
    events: Vec<egui::Event>,
) -> (Tree, Strings) {
    let strings = Strings::for_system(locale, System::Macos);
    let list = listed(&[("a", "Desk"), ("b", "Room")]);
    let items = match optional.camera {
        Some((true, _)) => camera_items(&strings, Some(&list), &CameraChoice::Automatic),
        _ => CameraItems {
            labels: Vec::new(),
            chosen: 0,
            choices: Vec::new(),
        },
    };
    // The run is English with no system language: a stored Korean changes
    // the next start, so the note stands; a stored English does not.
    let language = if optional.language_note {
        LanguageChoice::Ko
    } else {
        LanguageChoice::En
    };
    let user = UserSettings {
        language,
        ..covering(WholeFrameFill::Image)
    };
    let tree = frame_high(ctx, (2000.0, true), events, |ui| {
        let section = optional.camera.map(|(_, note)| CameraSection {
            items: &items,
            note,
        });
        let fill = FillSection {
            link: true,
            ..no_fill()
        };
        let parts = (
            &user,
            section,
            fill,
            optional.auto_update,
            optional.covering,
        );
        settings_view(ui, &strings, parts, &english_start(), None);
    });
    (tree, strings)
}

/// One group as the lines see it: its header's message, when a header is
/// painted (a camera section with no rows has none; it names the group
/// too), and the message of the last note under it, when one stands.
struct Block {
    header: Option<&'static str>,
    last_note: Option<&'static str>,
}

/// The groups `optional` shows, in order.
fn blocks(optional: Optional) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some((rows, note)) = optional.camera
        && (rows || note)
    {
        blocks.push(Block {
            header: rows.then_some(CAMERA_ID),
            last_note: note.then_some(CAMERA_NOTE_ID),
        });
    }
    blocks.push(Block {
        header: Some(FACE_LOST_ID),
        last_note: (optional.covering == Covering::Off).then_some(FACE_LOST_OFF_NOTE_ID),
    });
    blocks.push(Block {
        header: Some(MARGIN_ID),
        last_note: None,
    });
    blocks.push(Block {
        header: Some(LANGUAGE_ID),
        last_note: optional.language_note.then_some(LANGUAGE_NOTE_ID),
    });
    if optional.auto_update {
        blocks.push(Block {
            header: Some(AUTO_UPDATE_ID),
            last_note: None,
        });
    }
    blocks
}

/// The painted bands between the groups: the rects filled with `theme`'s
/// `bg-layer-basement`, top to bottom.
fn dividers(tree: &Tree, theme: egui::Theme) -> Vec<Rect> {
    let fill = tokens::palette(theme).bg_layer_basement.color32();
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let egui::Shape::Rect(rect) = shape
            && rect.fill == fill
        {
            found.push(rect.rect);
        }
    });
    found.sort_by(|a, b| a.top().total_cmp(&b.top()));
    found
}

/// The painted rect of the header `id`, painted once.
fn header_rect(tree: &Tree, strings: &Strings, id: &str) -> Rect {
    let label = strings.label(id);
    let painted = crate::window::test_support::painted_texts(tree, &label);
    let [text] = painted[..] else {
        panic!("{label} painted {} times", painted.len());
    };
    text.galley.rect.translate(text.pos.to_vec2())
}

/// The bounds of the label node showing the note `id`.
fn note_rect(tree: &Tree, strings: &Strings, id: &str) -> Rect {
    let text = strings.label(id);
    let node = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::Label && node.value() == Some(text.as_str()))
        .unwrap_or_else(|| panic!("no note {text}"));
    bounds(node)
}

/// The rect of the group `id`'s rows.
fn group_rect(tree: &Tree, strings: &Strings, id: &str) -> Rect {
    let label = strings.label(id);
    let node = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioGroup && node.label() == Some(label.as_str()))
        .unwrap_or_else(|| panic!("no group {label}"));
    bounds(node)
}

/// Where the group `block` ends: 16 under its last note's text, or the
/// bottom of its last row.
fn block_end(tree: &Tree, strings: &Strings, block: &Block) -> f32 {
    match (block.last_note, block.header) {
        (Some(note), _) => note_rect(tree, strings, note).bottom() + space::X4,
        (None, Some(header)) => group_rect(tree, strings, header).bottom(),
        (None, None) => panic!("a block with nothing drawn"),
    }
}

/// Where the group `block` starts: its header's text, or its note.
fn block_start(tree: &Tree, strings: &Strings, block: &Block) -> f32 {
    match (block.header, block.last_note) {
        (Some(header), _) => header_rect(tree, strings, header).top(),
        (None, Some(note)) => note_rect(tree, strings, note).top(),
        (None, None) => panic!("a block with nothing drawn"),
    }
}

/// One band after each group, the last before 가림 정보: each 8 high, the
/// list's full width from edge to edge (가림 정보's row spans it), starting
/// where its group ends; the next header's text 16 under its bottom edge
/// (the header's own padding), or 가림 정보's row right under it.
fn assert_dividers(tree: &Tree, strings: &Strings, optional: Optional, theme: egui::Theme) {
    let context = format!("{optional:?} {theme:?}");
    let lines = dividers(tree, theme);
    let blocks = blocks(optional);
    assert_eq!(lines.len(), blocks.len(), "{context}: {lines:?}");
    let about = rect_of(tree, &strings.label(ABOUT_ID));
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    for (index, (line, block)) in lines.iter().zip(&blocks).enumerate() {
        let context = format!("{context}, band {index}: {line:?}");
        assert!(near(line.height(), space::X2), "{context}");
        assert!(near(line.left(), about.left()), "{context}");
        assert!(near(line.right(), about.right()), "{context}");
        let end = block_end(tree, strings, block);
        assert!(near(line.top(), end), "{context}: the group ends at {end}");
        let below = match blocks.get(index + 1) {
            Some(next) => {
                let header = next.header.expect("a header after the first group");
                header_rect(tree, strings, header).top() - space::X4
            }
            None => about.top(),
        };
        assert!(near(line.bottom(), below), "{context}: next at {below}");
    }
}

/// A context in `theme`.
fn in_theme(theme: egui::Theme) -> egui::Context {
    let ctx = themed();
    ctx.set_theme(theme);
    ctx
}

#[test]
fn a_divider_stands_between_groups_and_never_first_or_last() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for locale in [Locale::En, Locale::Ko] {
            let (tree, strings) = whole_settings(&in_theme(theme), locale, EVERYTHING, Vec::new());
            assert_dividers(&tree, &strings, EVERYTHING, theme);
            // Nothing above the first line but the first group, and the
            // last stands above 가림 정보, the list's last row.
            let lines = dividers(&tree, theme);
            let first = header_rect(&tree, &strings, CAMERA_ID);
            let about = rect_of(&tree, &strings.label(ABOUT_ID));
            assert!(lines.iter().all(|line| line.top() > first.bottom()));
            assert!(lines.iter().all(|line| line.bottom() <= about.top()));
        }
    }
}

#[test]
fn the_divider_count_follows_the_shown_groups() {
    let cameras = [
        None,
        Some((true, false)),
        Some((true, true)),
        // A section with no rows counts only when its note stands.
        Some((false, true)),
        Some((false, false)),
    ];
    for locale in [Locale::En, Locale::Ko] {
        for camera in cameras {
            for auto_update in [true, false] {
                for (language_note, covering) in [
                    (true, Covering::On),
                    (true, Covering::Off),
                    (false, Covering::On),
                    (false, Covering::Off),
                ] {
                    let optional = Optional {
                        camera,
                        language_note,
                        auto_update,
                        covering,
                    };
                    for theme in [egui::Theme::Light, egui::Theme::Dark] {
                        let ctx = in_theme(theme);
                        let (tree, strings) = whole_settings(&ctx, locale, optional, Vec::new());
                        assert_dividers(&tree, &strings, optional, theme);
                    }
                }
            }
        }
    }
}

/// Drawn narrower than the window, each band still spans the list from edge
/// to edge.
#[test]
fn the_band_spans_the_lists_full_width() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for locale in [Locale::En, Locale::Ko] {
            let mut screen = Screen::new(locale, UserSettings::default());
            screen.ctx.set_theme(theme);
            let width = size::WINDOW_WIDTH - 100.0;
            let tree = screen.pass_within(width);
            let about = rect_of(&tree, &screen.label(ABOUT_ID));
            let bands = dividers(&tree, theme);
            assert!(!bands.is_empty(), "{locale:?} {theme:?}");
            for band in bands {
                let context = format!("{locale:?} {theme:?}: {band:?} vs {about:?}");
                assert!((band.left() - about.left()).abs() < 0.01, "{context}");
                assert!((band.right() - about.right()).abs() < 0.01, "{context}");
                assert!((band.width() - width).abs() < 0.01, "{context}");
            }
        }
    }
}

#[test]
fn a_divider_is_no_node_and_takes_no_focus() {
    let cases = [egui::Theme::Light, egui::Theme::Dark]
        .into_iter()
        .flat_map(|theme| [(theme, Locale::En), (theme, Locale::Ko)]);
    for (theme, locale) in cases {
        let ctx = in_theme(theme);
        let (tree, strings) = whole_settings(&ctx, locale, EVERYTHING, Vec::new());
        // No named, valued or focusable node stands on a band.
        let lines = dividers(&tree, theme);
        assert_eq!(lines.len(), blocks(EVERYTHING).len(), "{locale:?}");
        for node in &tree.nodes {
            let named = node.label().is_some() || node.value().is_some();
            let focusable = node.supports_action(egui::accesskit::Action::Focus);
            if named || focusable {
                let at = bounds(node);
                for line in &lines {
                    let on = at.intersect(*line).is_positive();
                    assert!(!on, "{locale:?}: {node:?} on {line:?}");
                }
            }
        }
        // The keyboard visits the groups and links as without the lines.
        let expected: Vec<Option<String>> = [
            CAMERA_ID,
            FACE_LOST_ID,
            FILL_ID,
            CHANGE_PICTURE_ID,
            MARGIN_ID,
            LANGUAGE_ID,
            AUTO_UPDATE_ID,
            ABOUT_ID,
        ]
        .into_iter()
        .map(|id| Some(strings.label(id)))
        .collect();
        let order: Vec<Option<String>> = expected
            .iter()
            .map(|_| {
                whole_settings(&ctx, locale, EVERYTHING, key(Key::Tab));
                let (tree, _) = whole_settings(&ctx, locale, EVERYTHING, Vec::new());
                tree.focus.and_then(|node| node.label().map(str::to_owned))
            })
            .collect();
        assert_eq!(order, expected, "{locale:?}");
    }
}

#[test]
fn no_divider_stands_inside_a_group() {
    let cases = [egui::Theme::Light, egui::Theme::Dark]
        .into_iter()
        .flat_map(|theme| [(theme, Locale::En), (theme, Locale::Ko)]);
    for (theme, locale) in cases {
        let ctx = in_theme(theme);
        let (tree, strings) = whole_settings(&ctx, locale, EVERYTHING, Vec::new());
        let lines = dividers(&tree, theme);
        assert_eq!(lines.len(), blocks(EVERYTHING).len(), "{locale:?}");
        // Header to rows, row to row, rows to notes, and the indented
        // block, which lies inside the face-lost group's rows.
        for block in blocks(EVERYTHING) {
            let (start, end) = (
                block_start(&tree, &strings, &block),
                block_end(&tree, &strings, &block),
            );
            for line in &lines {
                let inside = line.top() >= start - 0.01 && line.top() < end - 0.01;
                assert!(!inside, "{locale:?}: {line:?} inside {start}..{end}");
            }
        }
        let fill = group_rect(&tree, &strings, FILL_ID);
        let clear = lines.iter().all(|line| !line.intersect(fill).is_positive());
        assert!(clear, "{locale:?}");
    }
}
