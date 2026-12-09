// SPDX-License-Identifier: GPL-3.0-or-later
//! The Settings list's radio rows, headless: the rows are driven by the
//! options they are given, not by a count or a position.

use super::*;
use crate::i18n::{LanguageChoice, Locale};
use crate::platform::System;
use crate::window::test_support::{Tree, bounds, click, frame, frame_high, key, themed};
use egui::Key;
use egui::accesskit::{Role, Toggled};
use garim_core::CoverStyle;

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
        settings_view(ui, &strings, (user, None), start, None);
    })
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
        settings_view(ui, &strings, (&user, Some(section)), &english_start(), None);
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

/// The sentence about the mask names its style, so it is drawn whatever
/// style is chosen, directly after the brief-loss note.
#[test]
fn the_mask_note_is_shown_under_every_style() {
    let styles = [
        CoverStyle::Mask,
        CoverStyle::WholeFace,
        CoverStyle::Mosaic,
        CoverStyle::Emoji,
    ];
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::for_system(locale, System::Macos);
        let (lost, mask) = (
            strings.label(FACE_LOST_NOTE_ID),
            strings.label(MASK_NOTE_ID),
        );
        for style in styles {
            let user = UserSettings {
                style,
                ..UserSettings::default()
            };
            let tree = settings_in(locale, &user, &english_start());
            let shows = |node: &&egui::accesskit::Node, text: &str| {
                node.label() == Some(text) || node.value() == Some(text)
            };
            let top_of = |text: &str| {
                let node = tree.nodes.iter().find(|node| shows(node, text));
                node.map(|node| bounds(node).top())
            };
            let (Some(lost_top), Some(mask_top)) = (top_of(&lost), top_of(&mask)) else {
                panic!("{locale:?} {style:?}: {:?}", tree.texts());
            };
            // Directly after: no other named node starts between the two.
            let between: Vec<_> = tree
                .nodes
                .iter()
                .filter(|node| (lost_top..mask_top).contains(&bounds(node).top()))
                .filter(|node| !shows(node, &lost))
                .filter_map(|node| node.label().or(node.value()))
                .collect();
            assert!(lost_top < mask_top, "{locale:?} {style:?}");
            assert!(between.is_empty(), "{locale:?} {style:?}: {between:?}");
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
