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
use garim_core::CoverStyle;

use std::collections::BTreeSet;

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
        let parts = (user, None, true, None, Covering::On);
        settings_view(ui, &strings, parts, start, None, true);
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
        let parts = (&user, Some(section), true, None, Covering::On);
        settings_view(ui, &strings, parts, &english_start(), None, true);
    })
}

/// A camera whose name is empty is offered under the window's word, in
/// both languages, and the select shows that word when it is chosen.
#[test]
fn the_camera_select_shows_the_unnamed_word_for_a_camera_with_no_name() {
    for (locale, word) in [
        (Locale::En, "Unnamed camera"),
        (Locale::Ko, "이름 없는 카메라"),
    ] {
        let strings = Strings::for_system(locale, System::Macos);
        let list = listed(&[("a", "Desk"), ("b", "")]);
        let items = camera_items(&strings, Some(&list), &chosen("b", ""));
        assert_eq!(items.labels[2], word, "{locale:?}");
        assert_eq!(items.chosen, 2, "{locale:?}");
        let tree = with_camera(locale, &items, false);
        let (_, combo) = camera_combo(&tree, &strings);
        assert_eq!(combo.value(), Some(word), "{locale:?}");
    }
}

/// The group is a `Label` node 카메라 with no language, then a combo box
/// labelled by it whose value is the chosen item's whole label; it stands
/// above every other group, and its field is inset as the language's.
#[test]
fn the_camera_group_is_a_label_before_a_combo_box_showing_the_chosen_item() {
    for locale in Locale::SHIPPED {
        let strings = Strings::for_system(locale, System::Macos);
        let list = listed(&[("a", "Desk"), ("b", "Room")]);
        let items = camera_items(&strings, Some(&list), &chosen("b", "Room"));
        let tree = with_camera(locale, &items, false);
        let (heading_id, heading) = heading_node(&tree, &strings.label(CAMERA_ID));
        assert_eq!(heading.language(), None, "{locale:?}");
        let (combo_id, combo) = camera_combo(&tree, &strings);
        assert_eq!(combo.labelled_by(), [heading_id], "{locale:?}");
        assert_eq!(combo.label(), None, "{locale:?}");
        assert_eq!(combo.value(), Some("Room"), "{locale:?}");
        let order = reading_order(&tree);
        let at = |id| order.iter().position(|each| *each == id);
        assert!(at(heading_id) < at(combo_id), "{locale:?}");
        // The topmost control on screen, not the first node in the tree.
        let field = bounds(combo);
        let others = tree.nodes.iter().filter(|node| {
            matches!(node.role(), Role::RadioGroup | Role::ComboBox) && bounds(node) != field
        });
        for other in others {
            assert!(
                field.bottom() <= bounds(other).top(),
                "{locale:?}: {other:?}"
            );
        }
        let language = bounds(language_combo(&tree).1);
        assert!((field.left() - language.left()).abs() < 0.01, "{locale:?}");
        assert!(
            (field.right() - language.right()).abs() < 0.01,
            "{locale:?}"
        );
        assert!(
            !tree
                .texts()
                .contains(&strings.label("settings-camera-note-in-use"))
        );
    }
}

/// The open list's options are the items in order, the stored one selected.
#[test]
fn the_camera_options_are_the_items_in_order() {
    let mut screen = Screen::with_cameras(Locale::En, &chosen("b", "Room"));
    let tree = screen.open_camera();
    let default = screen
        .strings
        .with_camera_name("settings-camera-default-named", "Desk");
    let expected = [
        (default, false),
        ("Desk".to_owned(), false),
        ("Room".to_owned(), true),
    ];
    assert_eq!(language_options(&tree), expected);
    for option in tree
        .nodes
        .iter()
        .filter(|n| n.role() == Role::ListBoxOption)
    {
        assert_eq!(option.language(), None, "{option:?}");
    }
}

/// A commit of another item reports its index, once; a commit of the
/// chosen item reports nothing.
#[test]
fn choosing_another_camera_reports_its_index_and_the_chosen_one_nothing() {
    let mut screen = Screen::with_cameras(Locale::En, &chosen("b", "Room"));
    screen.open_camera();
    screen.pass(key(Key::ArrowUp));
    screen.pass(key(Key::Enter));
    screen.pass(Vec::new());
    assert_eq!(screen.cameras, [1]);
    // The stored choice is still Room: the caller has not applied it.
    screen.cameras.clear();
    screen.open_camera();
    screen.pass(key(Key::Enter));
    screen.pass(Vec::new());
    assert!(screen.cameras.is_empty(), "{:?}", screen.cameras);
    assert_eq!(screen.out.chosen, None);
}

/// Under a dialog the select is disabled and nothing opens it.
#[test]
fn the_camera_select_is_disabled_under_a_dialog() {
    let mut screen = Screen::with_cameras(Locale::En, &CameraChoice::Automatic);
    screen.enabled = false;
    let tree = screen.pass(Vec::new());
    let (_, combo) = camera_combo(&tree, &screen.strings);
    assert!(combo.is_disabled());
    screen.click(bounds(combo).center());
    screen.pass(Vec::new());
    assert!(!crate::window::select::is_open(&screen.ctx, camera_group()));
    assert!(screen.cameras.is_empty());
}

/// Names of 64 characters, the most a label keeps: Latin, then Hangul.
fn long_names() -> [String; 2] {
    [
        "Integrated Front Camera with Wide Angle Lens and Auto Focus 4K60".to_owned(),
        "영상회의카메라용".repeat(8),
    ]
}

/// Each item's whole label is painted, closed (the chosen one in the
/// field) and open (every one in the list), and the field's value keeps
/// it whole: the endings " (2)", "· 연결되지 않음" and the default's
/// "(<name>)" included.
#[test]
fn a_64_character_camera_name_is_shown_whole_closed_and_open() {
    for name in long_names() {
        let name = name.as_str();
        assert_eq!(
            name.chars().count(),
            crate::view_model::LABEL_CHARS,
            "{name}"
        );
        let mut screen = Screen::new(Locale::Ko, UserSettings::default());
        let list = listed(&[("a", name), ("b", name)]);
        let items = camera_items(&screen.strings, Some(&list), &chosen("z", name));
        let labels = items.labels.clone();
        let default = screen
            .strings
            .with_camera_name("settings-camera-default-named", name);
        let expected = [
            default,
            name.to_owned(),
            format!("{name} (2)"),
            format!("{name} · 연결되지 않음"),
        ];
        assert_eq!(labels, expected);
        screen.camera = Some(items);
        let tree = screen.pass(Vec::new());
        let (_, combo) = camera_combo(&tree, &screen.strings);
        assert_eq!(combo.value(), Some(labels[3].as_str()));
        assert_whole(&tree, &labels[3], bounds(combo));
        // Rows of four lines scroll: the highlight walks from the first to
        // the last, bringing each into view.
        screen.open_camera();
        screen.pass(key(Key::Home));
        for (index, label) in labels.iter().enumerate() {
            if index > 0 {
                screen.pass(key(Key::ArrowDown));
            }
            let tree = screen.pass(Vec::new());
            let list = bounds(tree.of_role(Role::ListBox).expect("no list"));
            assert_whole(&tree, label, list);
        }
        assert!(screen.cameras.is_empty());
    }
}

/// `label` is painted once inside `area`, on more than one line when it
/// is long, and not cut.
fn assert_whole(tree: &Tree, label: &str, area: Rect) {
    let painted = crate::window::test_support::painted_texts(tree, label);
    let inside: Vec<_> = painted
        .iter()
        .filter(|text| area.contains(text.pos))
        .collect();
    let [text] = inside[..] else {
        panic!("{label}: painted {} times in {area:?}", inside.len());
    };
    assert!(!text.galley.elided, "{label}: cut");
}

/// The camera list open over the face-lost rows; the items change in the
/// pass right before a press, and the press and its release land on a
/// face-lost row where the list stood: no setting is reported.
#[test]
fn a_click_where_the_closed_camera_list_stood_changes_no_other_setting() {
    let (mut screen, row, _) = camera_list_over_a_face_lost_row();
    // Room and Desk swapped: another key.
    let other = listed(&[("b", "Room"), ("a", "Desk")]);
    let items = camera_items(&screen.strings, Some(&other), &CameraChoice::Automatic);
    screen.camera = Some(items);
    screen.pass(vec![egui::Event::PointerMoved(row)]);
    let open = crate::window::select::is_open(&screen.ctx, camera_group());
    assert!(!open, "the list stayed open");
    let outputs = screen.press_and_release(row);
    for out in outputs {
        assert_eq!(out.chosen, None);
        assert!(!out.ask_as_is);
    }
    screen.pass(Vec::new());
    assert_eq!(screen.user, covering());
    assert!(screen.cameras.is_empty(), "{:?}", screen.cameras);
}

/// The control of the test above: the same list closed by Escape, the
/// items unchanged, and the same click at once chooses that row.
#[test]
fn a_click_where_the_camera_list_stood_after_escape_is_taken() {
    let (mut screen, row, value) = camera_list_over_a_face_lost_row();
    screen.pass(key(Key::Escape));
    let open = crate::window::select::is_open(&screen.ctx, camera_group());
    assert!(!open, "Escape left the list open");
    screen.pass(vec![egui::Event::PointerMoved(row)]);
    let outputs = screen.press_and_release(row);
    let expected = UserSettings {
        face_lost: value,
        ..covering()
    };
    assert_eq!(outputs[1].chosen, Some(expected));
}

/// The camera group stops being shown while its list is open, in the pass
/// right before a press: everything under it moves up, and a press inside
/// the old list's rectangle on another face-lost row reports nothing; the
/// same click once the guard's time has passed is taken.
#[test]
fn the_camera_group_vanishing_under_its_open_list_guards_where_the_list_stood() {
    let mut screen = Screen::with_cameras(Locale::En, &CameraChoice::Automatic);
    screen.user = covering();
    let tree = screen.open_camera();
    let list = bounds(tree.of_role(Role::ListBox).expect("no list"));
    screen.camera = None;
    let tree = screen.pass(Vec::new());
    let found = FACE_LOST
        .iter()
        .filter(|choice| !choice.asks_first && choice.value != screen.user.face_lost)
        .map(|choice| {
            let centre = rect_of(&tree, &screen.label(choice.label_id)).center();
            (centre, choice.value)
        })
        .find(|(centre, _)| list.contains(*centre));
    let (row, value) = found.expect("no other face-lost row where the list stood");
    // The pointer comes with the press, so the drop is the pass before it.
    let button = |pressed| egui::Event::PointerButton {
        pos: row,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |screen: &mut Screen| {
        screen.pass(vec![egui::Event::PointerMoved(row), button(true)]);
        let pressed = screen.out;
        screen.pass(vec![button(false)]);
        [pressed, screen.out]
    };
    for out in click(&mut screen) {
        assert_eq!(out.chosen, None);
        assert!(!out.ask_as_is);
    }
    assert_eq!(screen.user, covering());
    // The harness's clock runs a sixtieth of a second a pass: 36 passes
    // take it past the guard's half second.
    for _ in 0..36 {
        screen.pass(Vec::new());
    }
    let outputs = click(&mut screen);
    let expected = UserSettings {
        face_lost: value,
        ..covering()
    };
    assert_eq!(outputs[1].chosen, Some(expected));
}

/// The same vanishing, a press at the centre of the select's old FIELD:
/// what moved up under it is a face-lost row that is not chosen; nothing
/// is reported, and the same click after the guard's time is taken.
#[test]
fn the_camera_group_vanishing_under_its_open_list_guards_where_its_field_stood() {
    vanished_field_press(|field| field.center());
}

/// The same 2 points inside the field's top edge. The face-lost group's
/// heading is as high as the camera group's (one line of the same style,
/// the same padding), so after the drop the first face-lost row starts
/// where the field did, and the press lands on it. (Above the field, where
/// only its grown margin reaches, stands that heading and nothing to click:
/// `select.rs` proves the margin with a button placed there.)
#[test]
fn the_camera_group_vanishing_guards_the_fields_top_edge() {
    vanished_field_press(|field| pos2(field.center().x, field.top() + 2.0));
}

/// The camera list open on a screen storing 영상을 끄기; the group dropped
/// for the pass right before a press at `at` of the field's old rectangle.
/// A face-lost row that is not chosen and does not ask first must stand
/// at `at` after the drop (each of the two ways it can fail has its own
/// message). The press reports nothing and leaves the user unchanged; the
/// same click after the guard's time chooses that row.
fn vanished_field_press(at: impl Fn(Rect) -> egui::Pos2) {
    let mut screen = Screen::with_cameras(Locale::En, &CameraChoice::Automatic);
    screen.user = covering();
    let tree = screen.open_camera();
    let field = bounds(camera_combo(&tree, &screen.strings).1);
    let at = at(field);
    screen.camera = None;
    let tree = screen.pass(Vec::new());
    let under = FACE_LOST.iter().find(|choice| {
        let name = screen.label(choice.label_id);
        tree.named(&name)
            .is_some_and(|node| bounds(node).contains(at))
    });
    let choice = under.unwrap_or_else(|| panic!("no face-lost row at {at:?} after the drop"));
    assert!(
        !choice.asks_first && choice.value != screen.user.face_lost,
        "the face-lost row at {at:?} asks first or is already chosen"
    );
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |screen: &mut Screen| {
        screen.pass(vec![egui::Event::PointerMoved(at), button(true)]);
        let pressed = screen.out;
        screen.pass(vec![button(false)]);
        [pressed, screen.out]
    };
    for out in click(&mut screen) {
        assert_eq!(out.chosen, None, "{at:?}");
        assert!(!out.ask_as_is, "{at:?}");
    }
    assert_eq!(screen.user, covering(), "{at:?}");
    // 36 passes of a sixtieth of a second: past the guard's half second.
    for _ in 0..36 {
        screen.pass(Vec::new());
    }
    let expected = UserSettings {
        face_lost: choice.value,
        ..covering()
    };
    assert_eq!(click(&mut screen)[1].chosen, Some(expected), "{at:?}");
}

/// A screen storing 영상을 끄기 with its camera list open, the centre of
/// the first face-lost row under the list that is not the stored choice
/// and does not ask first, and that row's value.
fn camera_list_over_a_face_lost_row() -> (Screen, egui::Pos2, FaceLost) {
    let mut screen = Screen::with_cameras(Locale::En, &CameraChoice::Automatic);
    screen.user = covering();
    let tree = screen.open_camera();
    let list = bounds(tree.of_role(Role::ListBox).expect("no list"));
    let found = FACE_LOST
        .iter()
        .filter(|choice| !choice.asks_first && choice.value != screen.user.face_lost)
        .map(|choice| {
            let centre = rect_of(&tree, &screen.label(choice.label_id)).center();
            (centre, choice.value)
        })
        .find(|(centre, _)| list.contains(*centre));
    let (row, value) = found.expect("no other face-lost row under the list");
    (screen, row, value)
}

/// Two cameras of one name that come back in the other order keep every
/// label and close an open list: the key carries their ids.
#[test]
fn the_same_labels_for_other_cameras_close_the_list() {
    let mut screen = Screen::new(Locale::En, UserSettings::default());
    let twins = listed(&[("a", "Cam"), ("b", "Cam")]);
    let items = camera_items(&screen.strings, Some(&twins), &CameraChoice::Automatic);
    let before = items.labels.clone();
    screen.camera = Some(items);
    screen.open_camera();
    let swapped = listed(&[("b", "Cam"), ("a", "Cam")]);
    let items = camera_items(&screen.strings, Some(&swapped), &CameraChoice::Automatic);
    assert_eq!(items.labels, before, "the labels changed");
    screen.camera = Some(items);
    let tree = screen.pass(Vec::new());
    assert!(!crate::window::select::is_open(&screen.ctx, camera_group()));
    assert!(tree.of_role(Role::ListBox).is_none());
    assert!(screen.cameras.is_empty());
}

/// A stored camera that is not listed keeps its name as stored; a line
/// break in it is drawn, and read, as a space.
#[test]
fn a_control_character_in_a_stored_absent_camera_name_is_shown_as_a_space() {
    let mut screen = Screen::new(Locale::Ko, UserSettings::default());
    let items = camera_items(&screen.strings, None, &chosen("z", "Old\ncam"));
    screen.camera = Some(items);
    let shown = "Old cam · 연결되지 않음";
    let tree = screen.pass(Vec::new());
    let (_, combo) = camera_combo(&tree, &screen.strings);
    assert_eq!(combo.value(), Some(shown));
    assert_whole(&tree, shown, bounds(combo));
    let tree = screen.open_camera();
    assert_eq!(language_names(&tree), ["기본 카메라", shown]);
}

/// The camera select is the list's first Tab stop, before 영상에서 얼굴을
/// 못 찾을 때.
#[test]
fn the_camera_select_is_the_first_tab_stop() {
    let mut screen = Screen::with_cameras(Locale::En, &CameraChoice::Automatic);
    screen.pass(Vec::new());
    let order = [screen.tab(), screen.tab()];
    let expected = [CAMERA_ID, FACE_LOST_ID].map(|id| Some(screen.label(id)));
    assert_eq!(order, expected);
}

/// The node `Label` showing `text`, and its id.
fn heading_node<'t>(
    tree: &'t Tree,
    text: &str,
) -> (egui::accesskit::NodeId, &'t egui::accesskit::Node) {
    let at = tree
        .nodes
        .iter()
        .position(|node| node.role() == Role::Label && node.value() == Some(text))
        .unwrap_or_else(|| panic!("no heading {text}"));
    (tree.ids[at], &tree.nodes[at])
}

/// The combo box labelled by the heading node showing `text`.
fn combo_labelled<'t>(
    tree: &'t Tree,
    text: &str,
) -> Option<(egui::accesskit::NodeId, &'t egui::accesskit::Node)> {
    let heading = tree
        .nodes
        .iter()
        .position(|node| node.role() == Role::Label && node.value() == Some(text))
        .map(|at| tree.ids[at])?;
    let at = tree
        .nodes
        .iter()
        .position(|node| node.role() == Role::ComboBox && node.labelled_by().contains(&heading))?;
    Some((tree.ids[at], &tree.nodes[at]))
}

/// The camera select's node.
fn camera_combo<'t>(
    tree: &'t Tree,
    strings: &Strings,
) -> (egui::accesskit::NodeId, &'t egui::accesskit::Node) {
    combo_labelled(tree, &strings.label(CAMERA_ID)).expect("no camera select")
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
    for locale in Locale::SHIPPED {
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

/// Without a section, or with a section of no items, there is no camera
/// group at all: no heading and no select.
#[test]
fn no_camera_section_draws_no_camera_group() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let camera = strings.label(CAMERA_ID);
    let tree = settings_in(Locale::En, &UserSettings::default(), &english_start());
    assert!(combo_labelled(&tree, &camera).is_none());
    assert!(showing(&tree, &camera).is_none());
    let empty = CameraItems {
        labels: Vec::new(),
        chosen: 0,
        choices: Vec::new(),
    };
    let tree = with_camera(Locale::En, &empty, false);
    assert!(combo_labelled(&tree, &camera).is_none());
    assert!(showing(&tree, &camera).is_none());
}

/// An absent chosen camera is listed last, under its stored name, chosen.
#[test]
fn an_absent_camera_is_drawn_last_and_chosen() {
    let mut screen = Screen::new(Locale::Ko, UserSettings::default());
    let items = camera_items(&screen.strings, None, &chosen("z", "Old cam"));
    screen.camera = Some(items);
    let tree = screen.open_camera();
    let absent = "Old cam · 연결되지 않음";
    assert_eq!(
        language_options(&tree),
        [("기본 카메라".to_owned(), false), (absent.to_owned(), true)]
    );
    assert_eq!(camera_combo(&tree, &screen.strings).1.value(), Some(absent));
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

// 언어: the globe, the title "Language" and the select.

/// The open language list's options, in order: each name and whether it
/// is the selected one.
fn language_options(tree: &Tree) -> Vec<(String, bool)> {
    let list = tree.of_role(Role::ListBox).expect("no open list");
    list.children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .filter(|node| node.role() == Role::ListBoxOption)
        .map(|node| {
            let name = node.label().unwrap_or_default().to_owned();
            (name, node.is_selected() == Some(true))
        })
        .collect()
}

fn language_names(tree: &Tree) -> Vec<String> {
    language_options(tree)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// The language group's heading: the `Label` node showing "Language".
fn language_heading(tree: &Tree) -> (egui::accesskit::NodeId, &egui::accesskit::Node) {
    let at = tree
        .nodes
        .iter()
        .position(|node| node.role() == Role::Label && node.value() == Some("Language"))
        .expect("no Language heading");
    (tree.ids[at], &tree.nodes[at])
}

/// The language select's node: the combo box its heading labels.
fn language_combo(tree: &Tree) -> (egui::accesskit::NodeId, &egui::accesskit::Node) {
    combo_labelled(tree, "Language").expect("no language select")
}

/// Every node id of `tree` in reading order: depth first from the root.
fn reading_order(tree: &Tree) -> Vec<egui::accesskit::NodeId> {
    let children: BTreeSet<_> = tree
        .nodes
        .iter()
        .flat_map(|node| node.children().iter().copied())
        .collect();
    let mut stack: Vec<_> = tree
        .ids
        .iter()
        .copied()
        .filter(|id| !children.contains(id))
        .collect();
    let mut order = Vec::new();
    while let Some(id) = stack.pop() {
        order.push(id);
        if let Some(node) = tree.node(id) {
            stack.extend(node.children().iter().rev().copied());
        }
    }
    order
}

/// The ids under `id` in `tree`, itself not included.
fn descendants(tree: &Tree, id: egui::accesskit::NodeId) -> Vec<egui::accesskit::NodeId> {
    let mut found = Vec::new();
    let mut stack = vec![id];
    while let Some(at) = stack.pop() {
        if let Some(node) = tree.node(at) {
            found.extend(node.children());
            stack.extend(node.children());
        }
    }
    found
}

/// The heading is the globe and a `Label` node "Language" in every window
/// language, carrying `en` in the Korean window and no language in the
/// English one; the select is labelled by it, has no name of its own, and
/// comes after it in reading order, both inside the list's node.
#[test]
fn the_language_group_is_the_globe_a_language_label_and_a_combo_box() {
    for (locale, tag) in [(Locale::Ko, Some("en")), (Locale::En, None)] {
        let strings = Strings::for_system(locale, System::Macos);
        let tree = settings_in(locale, &UserSettings::default(), &english_start());
        let (heading_id, heading) = language_heading(&tree);
        assert_eq!(heading.language(), tag, "{locale:?}");
        let (combo_id, combo) = language_combo(&tree);
        assert_eq!(combo.labelled_by(), [heading_id], "{locale:?}");
        assert_eq!(combo.label(), None, "{locale:?}");
        let order = reading_order(&tree);
        let at = |id| order.iter().position(|each| *each == id);
        assert!(at(heading_id) < at(combo_id), "{locale:?}: {order:?}");
        let list = tree
            .nodes
            .iter()
            .zip(&tree.ids)
            .find(|(node, _)| node.children().contains(&heading_id))
            .map(|(_, id)| *id)
            .expect("the heading has a parent");
        assert!(descendants(&tree, list).contains(&combo_id), "{locale:?}");
        let title = header_rect(&tree, &strings, LANGUAGE_ID);
        let colour = tokens::palette(egui::Theme::Light).fg_neutral.color32();
        let centre = pos2(title.left() - space::X2 - 9.0, title.center().y);
        assert!(
            icons::is_painted(&tree, Icon::Globe, centre, 18.0, colour),
            "{locale:?}: no globe left of {title:?}"
        );
    }
}

/// The select shows the stored choice's name as its value, with that
/// entry's language when it is not the window's.
#[test]
fn the_combo_box_shows_the_stored_choice_with_its_language() {
    let cases = [
        (Locale::Ko, LanguageChoice::En, "English", Some("en")),
        (
            Locale::Ko,
            LanguageChoice::System,
            "시스템 언어 따르기",
            None,
        ),
        (Locale::Ko, LanguageChoice::Ko, "한국어", None),
        (Locale::En, LanguageChoice::Ko, "한국어", Some("ko")),
        (Locale::En, LanguageChoice::En, "English", None),
        (
            Locale::En,
            LanguageChoice::System,
            "Follow the system language",
            None,
        ),
    ];
    for (locale, stored, value, tag) in cases {
        let user = UserSettings {
            language: stored,
            ..UserSettings::default()
        };
        let tree = settings_in(locale, &user, &english_start());
        let (_, combo) = language_combo(&tree);
        assert_eq!(combo.value(), Some(value), "{locale:?} {stored:?}");
        assert_eq!(combo.language(), tag, "{locale:?} {stored:?}");
    }
}

/// Down to 한국어 and Enter in the open list choose it: the pass of Enter
/// returns the settings with it, and the note that the language changes at
/// the next start shows in that same pass.
#[test]
fn choosing_an_entry_reports_the_setting_and_the_note_follows_in_the_same_pass() {
    let mut screen = Screen::new(Locale::En, UserSettings::default());
    let note = screen.label(LANGUAGE_NOTE_ID);
    let korean = LANGUAGES
        .iter()
        .position(|choice| choice.value == LanguageChoice::Ko)
        .expect("한국어 is listed");
    screen.open_language();
    let mut tree = None;
    for _ in 0..korean {
        tree = Some(screen.pass(key(Key::ArrowDown)));
    }
    let tree = tree.expect("한국어 is below the first entry");
    assert_eq!(screen.out.chosen, None);
    assert!(!tree.texts().contains(&note), "a note before the choice");
    let tree = screen.pass(key(Key::Enter));
    let expected = UserSettings {
        language: LanguageChoice::Ko,
        ..UserSettings::default()
    };
    assert_eq!(screen.out.chosen, Some(expected));
    assert!(tree.texts().contains(&note), "no note in the choosing pass");
}

/// The list is the follow row, then each shipped language by its own name
/// in `Locale::SHIPPED`'s order, in every window language.
#[test]
fn the_language_select_lists_system_then_the_shipped_languages() {
    const NAMES: [&str; 12] = [
        "Bahasa Indonesia",
        "Deutsch",
        "English",
        "Español",
        "Français",
        "Polski",
        "Português (Brasil)",
        "Türkçe",
        "Русский",
        "Українська",
        "日本語",
        "한국어",
    ];
    assert_eq!(LANGUAGES.len(), Locale::SHIPPED.len() + 1);
    for locale in Locale::SHIPPED {
        let mut screen = Screen::new(locale, UserSettings::default());
        let names = language_names(&screen.open_language());
        let follow = screen.label("settings-language-system");
        let mut expected = vec![follow.as_str()];
        expected.extend(NAMES);
        assert_eq!(names, expected, "{locale:?}");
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

/// Whether the open list's option named `name` lies inside the list box's
/// bounds: what a click can reach.
fn option_inside_the_list(tree: &Tree, name: &str) -> bool {
    let Some(list) = tree.of_role(Role::ListBox) else {
        return false;
    };
    let option = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::ListBoxOption && node.label() == Some(name));
    option.is_some_and(|node| bounds(list).contains_rect(bounds(node)))
}

/// The list shows fewer rows than the select has entries, yet opening it,
/// by a click and by the keyboard, shows the chosen row inside the list:
/// the last entry when it is chosen, the first when the follow row is.
#[test]
fn opening_the_language_list_shows_the_chosen_row_inside_it() {
    let (first, last) = (&LANGUAGES[0], &LANGUAGES[LANGUAGES.len() - 1]);
    for choice in [first, last] {
        for by_click in [true, false] {
            let user = UserSettings {
                language: choice.value,
                ..UserSettings::default()
            };
            let mut screen = Screen::new(Locale::En, user);
            let name = screen.label(choice.label_id);
            let mut tree = if by_click {
                let tree = screen.pass(Vec::new());
                screen.click(bounds(language_combo(&tree).1).center());
                screen.pass(Vec::new())
            } else {
                screen.open_language()
            };
            let mut inside = false;
            for _ in 0..4 {
                inside = option_inside_the_list(&tree, &name);
                if inside {
                    break;
                }
                tree = screen.pass(Vec::new());
            }
            assert!(inside, "{name}, by click {by_click}");
            // The list shows fewer rows than it holds: with the first entry
            // chosen and shown, the last is out of view, or this test proves
            // nothing.
            if std::ptr::eq(choice, first) {
                let last_name = screen.label(last.label_id);
                assert!(
                    !option_inside_the_list(&tree, &last_name),
                    "{last_name} is shown with {name} chosen: the list shows every row"
                );
            }
        }
    }
}

/// Every entry of the Language select is named in [`SETTINGS_IDS`], so the
/// tests that hold every file to that list hold its name too.
#[test]
fn the_settings_ids_name_every_language_entry() {
    for choice in LANGUAGES {
        assert!(
            SETTINGS_IDS.contains(&choice.label_id),
            "{}",
            choice.label_id
        );
    }
}

/// Each language's entry carries its tag in any window not in that
/// language; the follow row carries none.
#[test]
fn each_language_entry_is_written_in_its_own_language() {
    for window in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        assert_eq!(written_in(LanguageChoice::System, window), None);
        for locale in Locale::SHIPPED {
            let choice = LanguageChoice::fixed(locale).unwrap();
            let expected = (locale != window).then_some(locale.tag());
            assert_eq!(written_in(choice, window), expected, "{window:?}");
        }
    }
    assert_eq!(
        written_in(LanguageChoice::Ko, Locale::En),
        Some("ko"),
        "Korean in an English window"
    );
    assert_eq!(
        written_in(LanguageChoice::De, Locale::En),
        Some("de"),
        "German in an English window"
    );
}

/// The options are the stored type's values, which have no pseudo locale,
/// and the list holds those three only, in every window language.
#[test]
fn language_row_lists_no_pseudo_locale() {
    let values: Vec<Option<LanguageChoice>> =
        LANGUAGES.iter().map(|choice| Some(choice.value)).collect();
    let mut expected = vec![Some(LanguageChoice::System)];
    expected.extend(Locale::SHIPPED.map(LanguageChoice::fixed));
    assert_eq!(values, expected);
    let ids: Vec<&str> = LANGUAGES.iter().map(|choice| choice.label_id).collect();
    let mut expected = vec!["settings-language-system"];
    expected.extend(Locale::SHIPPED.map(Locale::endonym_id));
    assert_eq!(ids, expected);
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let mut screen = Screen::new(locale, UserSettings::default());
        let names = language_names(&screen.open_language());
        let expected: Vec<String> = LANGUAGES
            .iter()
            .map(|choice| screen.label(choice.label_id))
            .collect();
        assert_eq!(names, expected, "{locale:?}");
        for name in &names {
            let lower = name.to_lowercase();
            assert!(!lower.contains("xa") && !lower.contains("pseudo"), "{name}");
        }
    }
}

/// The open list selects the stored choice, and only it.
#[test]
fn the_language_group_shows_the_stored_choice() {
    for (index, stored) in LANGUAGES.iter().map(|choice| choice.value).enumerate() {
        let user = UserSettings {
            language: stored,
            ..UserSettings::default()
        };
        let mut screen = Screen::new(Locale::En, user);
        let chosen: Vec<bool> = language_options(&screen.open_language())
            .into_iter()
            .map(|(_, on)| on)
            .collect();
        let expected: Vec<bool> = (0..LANGUAGES.len()).map(|at| at == index).collect();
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
        (Locale::En, "qaa-QA", LanguageChoice::System, false),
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
    for locale in Locale::SHIPPED {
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
    for locale in Locale::SHIPPED {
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

/// The group stands after 언어 and its note, before 가림을 만든 이유.
#[test]
fn the_auto_update_group_sits_after_the_language_group() {
    for locale in Locale::SHIPPED {
        let user = UserSettings {
            language: LanguageChoice::Ko,
            ..UserSettings::default()
        };
        let mut screen = Screen::new(locale, user);
        let tree = screen.pass(Vec::new());
        let note = screen.label("settings-language-note");
        let note = bounds(showing(&tree, &note).expect("the language note"));
        let language = bounds(language_combo(&tree).1);
        let group = rect_of(&tree, &screen.label("settings-auto-update"));
        let story = rect_of(&tree, &screen.label(STORY_ID));
        assert!(language.bottom() <= group.top(), "{locale:?}");
        assert!(note.bottom() <= group.top(), "{locale:?}: under the note");
        assert!(
            group.bottom() <= story.top(),
            "{locale:?}: above the info rows"
        );
    }
}

// The face-lost group on a Settings screen that stores its choices.

/// A Settings screen whose choices are stored at once, as the App's
/// `take_settings` stores them (그대로 보여주기's question aside), tall
/// enough that nothing scrolls; the last pass's output.
struct Screen {
    ctx: egui::Context,
    strings: Strings,
    user: UserSettings,
    /// Whether the 자동 업데이트 group is drawn (macOS's answer).
    auto_update: bool,
    /// Covering as the App holds it.
    covering: Covering,
    /// The camera group's items, when it is shown.
    camera: Option<CameraItems>,
    /// No dialog is open.
    enabled: bool,
    out: SettingsOutput,
    /// Every camera index reported, in order.
    cameras: Vec<usize>,
}

impl Screen {
    fn new(locale: Locale, user: UserSettings) -> Screen {
        Screen {
            ctx: themed(),
            strings: Strings::for_system(locale, System::Macos),
            user,
            auto_update: true,
            covering: Covering::On,
            camera: None,
            enabled: true,
            out: SettingsOutput::default(),
            cameras: Vec::new(),
        }
    }

    /// A screen in `locale` whose camera group shows Desk and Room, the
    /// first the default, with `stored` chosen.
    fn with_cameras(locale: Locale, stored: &CameraChoice) -> Screen {
        let mut screen = Screen::new(locale, UserSettings::default());
        let list = listed(&[("a", "Desk"), ("b", "Room")]);
        screen.camera = Some(camera_items(&screen.strings, Some(&list), stored));
        screen
    }

    fn draw(&mut self, ui: &mut Ui) {
        let section = self
            .camera
            .as_ref()
            .map(|items| CameraSection { items, note: false });
        let parts = (&self.user, section, self.auto_update, None, self.covering);
        let language = english_start();
        self.out = settings_view(ui, &self.strings, parts, &language, None, self.enabled);
        if let Some(next) = self.out.chosen {
            self.user = next;
        }
        self.cameras.extend(self.out.camera);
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

    /// A press and a release at `at`, in two passes; their outputs.
    fn press_and_release(&mut self, at: egui::Pos2) -> [SettingsOutput; 2] {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![button(true)]);
        let pressed = self.out;
        self.pass(vec![button(false)]);
        [pressed, self.out]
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

    /// The name of the node with the keyboard focus after a Tab and a
    /// pass with nothing.
    fn tab(&mut self) -> Option<String> {
        self.pass(key(Key::Tab));
        focus_name(&self.pass(Vec::new()))
    }

    /// The language select focused by Tab and its list opened by Down; the
    /// tree of the pass after the opening one.
    fn open_language(&mut self) -> Tree {
        self.pass(Vec::new());
        let focused =
            |ctx: &egui::Context| ctx.memory(|memory| memory.has_focus(language_select()));
        for _ in 0..8 {
            if focused(&self.ctx) {
                break;
            }
            self.pass(key(Key::Tab));
        }
        assert!(focused(&self.ctx), "Tab never reached the language select");
        self.pass(key(Key::ArrowDown));
        self.pass(Vec::new())
    }

    /// The camera select's field clicked, its list opened; the tree of the
    /// pass after.
    fn open_camera(&mut self) -> Tree {
        let tree = self.pass(Vec::new());
        let field = bounds(camera_combo(&tree, &self.strings).1);
        self.click(field.center());
        let tree = self.pass(Vec::new());
        let open = crate::window::select::is_open(&self.ctx, camera_group());
        assert!(open, "the camera list is not open");
        tree
    }
}

/// The name of the focused node in `tree`: its own, or the text of the node
/// that labels it.
fn focus_name(tree: &Tree) -> Option<String> {
    let focus = tree.focus.as_ref()?;
    if let Some(label) = focus.label() {
        return Some(label.to_owned());
    }
    let by = tree.node(*focus.labelled_by().first()?)?;
    by.label().or(by.value()).map(str::to_owned)
}

/// 영상을 끄기 chosen.
fn covering() -> UserSettings {
    UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    }
}

/// The face-lost group drawn in `locale` with the default choice and with
/// 영상을 끄기 chosen, each with its tree.
fn face_lost_screens(locale: Locale) -> [(Screen, Tree); 2] {
    [UserSettings::default(), covering()].map(|user| {
        let mut screen = Screen::new(locale, user);
        let tree = screen.pass(Vec::new());
        (screen, tree)
    })
}

/// Every option of 영상에서 얼굴을 못 찾을 때 has a line under its name, and
/// the line as painted in the window takes one or two rows.
#[test]
fn every_face_lost_option_has_a_line_of_at_most_two_rows() {
    // Every line over two rows is collected, so one run names them all.
    let mut failures = Vec::new();
    for locale in Locale::SHIPPED {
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
                if !(1..=2).contains(&rows) {
                    let wrap = galley.galley.job.wrap.max_width;
                    let chars: Vec<(Locale, usize)> = Locale::SHIPPED
                        .map(|other| (other, Strings::new(other).label(id).chars().count()))
                        .to_vec();
                    failures.push(format!(
                        "{locale:?} {open:?} {id}: {rows} rows (2 allowed) at {wrap} pt: \
                         {line:?}; characters {chars:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Each option's node carries its line as its description; every line
/// differs from its option's name and from the other options' lines.
#[test]
fn every_face_lost_option_reads_its_line_as_its_description() {
    for locale in Locale::SHIPPED {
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

/// With 영상을 끄기 chosen, nothing is drawn
/// under its row: the group's items are its four options, no node is named
/// as a fill choice or a link to the picker would be, and the freeze row
/// starts where the cover row ends.
#[test]
fn the_cover_option_has_no_rows_under_it() {
    let retired = [
        (Locale::Ko, ["가릴 화면", "단색", "이미지", "이미지 바꾸기"]),
        (
            Locale::En,
            ["Cover with", "Solid colour", "Image", "Change image"],
        ),
    ];
    for (locale, names) in retired {
        let user = UserSettings {
            face_lost: FaceLost::Cover,
            ..UserSettings::default()
        };
        let mut screen = Screen::new(locale, user);
        let tree = screen.pass(Vec::new());
        let options: Vec<String> = FACE_LOST
            .iter()
            .map(|choice| screen.label(choice.label_id))
            .collect();
        assert_eq!(
            names_of(&tree, &screen.label(FACE_LOST_ID)),
            options,
            "{locale:?}"
        );
        for name in names {
            assert!(tree.named(name).is_none(), "{locale:?}: {name}");
        }
        // The chosen background picture's name is shown nowhere here.
        let index = crate::artwork::BackgroundPicture::ALL
            .iter()
            .position(|picture| *picture == screen.user.background_picture)
            .expect("one of ALL");
        let picture = screen.label(crate::window::picker_view::PICTURE_IDS[index]);
        assert!(showing(&tree, &picture).is_none(), "{locale:?}: {picture}");
        let cover = rect_of(&tree, &screen.label("settings-face-lost-cover"));
        let freeze = rect_of(&tree, &screen.label("settings-face-lost-freeze"));
        assert!(
            (freeze.top() - cover.bottom()).abs() < 0.01,
            "{locale:?}: {cover:?} {freeze:?}"
        );
    }
}

/// The bounds of the node named `name`.
fn rect_of(tree: &Tree, name: &str) -> Rect {
    bounds(tree.named(name).unwrap_or_else(|| panic!("no {name}")))
}

/// The node that shows `text`: a label node carries it as its value, the
/// others as their name.
fn showing<'t>(tree: &'t Tree, text: &str) -> Option<&'t egui::accesskit::Node> {
    tree.nodes
        .iter()
        .find(|node| node.label() == Some(text) || node.value() == Some(text))
}

/// The labels of the nodes the keyboard focus lands on over `tabs` Tabs.
fn tab_order(user: UserSettings, tabs: usize) -> (Screen, Vec<Option<String>>) {
    let mut screen = Screen::new(Locale::En, user);
    screen.pass(Vec::new());
    let order = (0..tabs).map(|_| screen.tab()).collect();
    (screen, order)
}

/// Under 영상을 끄기 the face-lost group is one Tab stop, and the next is
/// 가리는 범위: nothing under the cover row takes the focus.
#[test]
fn the_face_lost_group_stays_one_tab_stop() {
    let (screen, order) = tab_order(covering(), 2);
    let expected = [FACE_LOST_ID, MARGIN_ID].map(|id| Some(screen.label(id)));
    assert_eq!(order, expected);
}

/// The language select is one Tab stop between 가리는 범위 and 자동
/// 업데이트.
#[test]
fn the_language_select_is_one_tab_stop_after_the_margin_group() {
    let (screen, order) = tab_order(UserSettings::default(), 4);
    let ids = [FACE_LOST_ID, MARGIN_ID, LANGUAGE_ID, AUTO_UPDATE_ID];
    assert_eq!(order, ids.map(|id| Some(screen.label(id))));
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

/// While covering is off the face-lost rows say, in one note under them,
/// that the setting is not used then; they stay editable. While covering
/// is on the note is not shown.
#[test]
fn the_face_lost_rows_say_they_are_unused_while_covering_is_off() {
    for locale in Locale::SHIPPED {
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

/// Under every option, 영상을 끄기 included, the face-lost group in the
/// list is laid out exactly as [`choice_rows`] lays it out alone.
#[test]
fn the_face_lost_group_is_plain_rows_under_every_option() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    for choice in FACE_LOST {
        let user = UserSettings {
            face_lost: choice.value,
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

/// Every group shown, each with its note; covering on.
const EVERYTHING: Optional = Optional {
    camera: Some((true, true)),
    language_note: true,
    auto_update: true,
    covering: Covering::On,
};

/// The height [`whole_settings`] lays the list out in.
const WHOLE_SETTINGS_HIGH: f32 = 2000.0;

/// One pass of the whole Settings body in `locale` showing `optional`,
/// with 영상을 끄기 stored, tall enough that nothing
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
        ..covering()
    };
    let tree = frame_high(ctx, (WHOLE_SETTINGS_HIGH, true), events, |ui| {
        let section = optional.camera.map(|(_, note)| CameraSection {
            items: &items,
            note,
        });
        let parts = (
            &user,
            section,
            optional.auto_update,
            None,
            optional.covering,
        );
        settings_view(ui, &strings, parts, &english_start(), None, true);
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
/// `bg-layer-basement`, top to bottom. The language select's field is not
/// one, nor the camera select's, though the light theme fills them with
/// the same colour (`bg-neutral-weak`).
fn dividers(tree: &Tree, theme: egui::Theme) -> Vec<Rect> {
    let fill = tokens::palette(theme).bg_layer_basement.color32();
    let fields: Vec<Rect> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::ComboBox)
        .map(bounds)
        .collect();
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let egui::Shape::Rect(rect) = shape
            && rect.fill == fill
            && !fields.contains(&rect.rect)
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

/// The rect of the group `id`'s rows; for 언어 and 카메라, its select's
/// field and the row's padding under it.
fn group_rect(tree: &Tree, strings: &Strings, id: &str) -> Rect {
    let select = match id {
        LANGUAGE_ID => Some(language_combo(tree).1),
        CAMERA_ID => Some(camera_combo(tree, strings).1),
        _ => None,
    };
    if let Some(node) = select {
        let field = bounds(node);
        return field.with_max_y(field.bottom() + space::X3);
    }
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

/// One band after each group, the last before the information rows: each
/// 8 high, the list's full width from edge to edge (가림을 만든 이유's row
/// spans it), starting where its group ends; the next header's text 16
/// under its bottom edge (the header's own padding), or 가림을 만든
/// 이유's row right under it.
fn assert_dividers(tree: &Tree, strings: &Strings, optional: Optional, theme: egui::Theme) {
    let context = format!("{optional:?} {theme:?}");
    let lines = dividers(tree, theme);
    let blocks = blocks(optional);
    assert_eq!(lines.len(), blocks.len(), "{context}: {lines:?}");
    let about = rect_of(tree, &strings.label(STORY_ID));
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

/// The four opening rows' names, in the list's order.
const OPENING_ROWS: [&str; 4] = [
    STORY_ID,
    info_view::AUTHOR_ID,
    info_view::VERSION_ID,
    info_view::LICENCES_ID,
];

/// Each opening row's chevron is Lucide's, in an 18-pt box 16 in from the
/// row's end, in `fg-neutral`, opaque in both themes.
#[test]
fn the_info_rows_chevrons_are_lucides_in_fg_neutral_in_both_themes() {
    use crate::window::icons::{self, Icon};
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let colour = tokens::palette(theme).fg_neutral.color32();
        assert_eq!(colour.a(), 255, "{theme:?}");
        let (tree, strings) = whole_settings(&in_theme(theme), Locale::En, EVERYTHING, Vec::new());
        let chevron = |id: &str| {
            let row = rect_of(&tree, &strings.label(id));
            let centre = pos2(row.right() - space::X4 - 9.0, row.center().y);
            icons::is_painted(&tree, Icon::ChevronRight, centre, 18.0, colour)
        };
        for id in OPENING_ROWS {
            assert!(chevron(id), "{theme:?} {id}");
        }
    }
}

/// The four information rows' rects, top to bottom.
fn info_rects(tree: &Tree, strings: &Strings) -> [Rect; 4] {
    OPENING_ROWS.map(|id| rect_of(tree, &strings.label(id)))
}

/// The list ends with 가림을 만든 이유, 만든이, 버전 and 오픈소스 라이선스,
/// each the list's width and a plain row's height, one right under
/// another, after 자동 업데이트.
#[test]
fn the_list_ends_with_four_info_rows_in_order() {
    for locale in Locale::SHIPPED {
        let (tree, strings) = whole_settings(&themed(), locale, EVERYTHING, Vec::new());
        let rows = info_rects(&tree, &strings);
        let group = group_rect(&tree, &strings, AUTO_UPDATE_ID);
        assert!(group.bottom() <= rows[0].top(), "{locale:?}");
        for pair in rows.windows(2) {
            assert!(
                (pair[1].top() - pair[0].bottom()).abs() < 0.01,
                "{locale:?}"
            );
        }
        for row in rows {
            assert!((row.height() - size::ROW_MIN).abs() < 0.01, "{locale:?}");
            assert!((row.width() - rows[0].width()).abs() < 0.01, "{locale:?}");
        }
    }
}

/// The four information rows are links, one Tab stop each, in order.
#[test]
fn the_four_info_rows_are_links_one_tab_stop_each() {
    let (tree, strings) = whole_settings(&themed(), Locale::En, EVERYTHING, Vec::new());
    for id in OPENING_ROWS {
        let node = tree.named(&strings.label(id)).expect("a row");
        assert_eq!(node.role(), Role::Link, "{id}");
    }
    let (_, order) = tab_order(UserSettings::default(), 9);
    let names: Vec<Option<String>> = OPENING_ROWS
        .iter()
        .map(|id| Some(strings.label(id)))
        .collect();
    assert_eq!(order[4..8], names[..], "{order:?}");
}

/// 오픈소스 라이선스 is a link like its neighbours: the licence's
/// identifier painted at its end left of the chevron, and carried as the
/// link's description, as 버전 carries its version.
#[test]
fn the_licence_row_is_a_link_with_its_identifier_and_a_chevron() {
    for locale in Locale::SHIPPED {
        let (tree, strings) = whole_settings(&themed(), locale, EVERYTHING, Vec::new());
        let name = strings.label(info_view::LICENCES_ID);
        let node = tree.named(&name).expect("the licence row");
        assert_eq!(node.role(), Role::Link, "{locale:?}");
        assert_eq!(node.description(), Some(info_view::LICENCE), "{locale:?}");
        let row = rect_of(&tree, &name);
        let [shown] = crate::window::test_support::painted_texts(&tree, info_view::LICENCE)[..]
        else {
            panic!("{locale:?}: the identifier is not painted once");
        };
        let at = shown.galley.rect.translate(shown.pos.to_vec2());
        let chevron_left = row.right() - space::X4 - 18.0;
        assert!(
            at.right() <= chevron_left,
            "{locale:?}: {at:?} over the chevron"
        );
        assert!(row.contains_rect(at), "{locale:?}: {at:?} outside {row:?}");
        assert!(at.center().x > row.center().x, "{locale:?}: not at the end");
    }
}

/// 버전 shows this build's version at its end, left of its chevron, and
/// carries it as its description.
#[test]
fn the_version_row_shows_the_version_before_its_chevron() {
    let (tree, strings) = whole_settings(&themed(), Locale::En, EVERYTHING, Vec::new());
    let name = strings.label(info_view::VERSION_ID);
    let row = rect_of(&tree, &name);
    let version = env!("CARGO_PKG_VERSION");
    let node = tree.named(&name).expect("the row");
    assert_eq!(node.description(), Some(version));
    let [shown] = crate::window::test_support::painted_texts(&tree, version)[..] else {
        panic!("the version is not painted once");
    };
    let at = shown.galley.rect.translate(shown.pos.to_vec2());
    let chevron_left = row.right() - space::X4 - 18.0;
    assert!(at.right() <= chevron_left, "{at:?} over the chevron");
    assert!(row.contains_rect(at), "{at:?} outside {row:?}");
}

/// The licence note and the copyright line follow the licence row as muted
/// labels, a row's padding apart, the copyright last of all.
#[test]
fn the_note_and_copyright_follow_the_licence_row_and_the_copyright_is_last() {
    for locale in Locale::SHIPPED {
        let ctx = themed();
        let (tree, strings) = whole_settings(&ctx, locale, EVERYTHING, Vec::new());
        let row = info_rects(&tree, &strings)[3];
        let note = note_label(&tree, &strings, info_view::LICENCES_NOTE_ID);
        let copyright = note_label(&tree, &strings, info_view::COPYRIGHT_ID);
        let rows = info_view::ROW.sum().y;
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        assert!(near(note.top() - row.bottom(), rows / 2.0), "{locale:?}");
        assert!(near(copyright.top() - note.bottom(), rows), "{locale:?}");
        let lowest = tree
            .nodes
            .iter()
            .map(|node| bounds(node).bottom())
            .filter(|bottom| *bottom < 1999.0)
            .fold(f32::MIN, f32::max);
        assert!(copyright.bottom() >= lowest - 0.5, "{locale:?}: not last");
        let muted = tokens::palette(ctx.theme()).fg_neutral_muted.color32();
        for id in [info_view::LICENCES_NOTE_ID, info_view::COPYRIGHT_ID] {
            let text = strings.label(id);
            let painted = crate::window::test_support::painted_texts(&tree, &text);
            assert_eq!(painted.len(), 1, "{locale:?} {id}");
            for shape in painted {
                let colours = shape.galley.job.sections.iter().map(|s| s.format.color);
                assert!(colours.into_iter().all(|c| c == muted), "{locale:?} {id}");
            }
        }
    }
}

/// The bounds of the one label node whose value is the message `id`.
fn note_label(tree: &Tree, strings: &Strings, id: &str) -> Rect {
    let text = strings.label(id);
    let found: Vec<&egui::accesskit::Node> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::Label && node.value() == Some(text.as_str()))
        .collect();
    assert_eq!(found.len(), 1, "{id}");
    bounds(found[0])
}

/// One band stands before the four rows and none between or after them:
/// the last band ends where the first row begins.
#[test]
fn one_band_stands_before_the_info_rows_and_none_between_them() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let (tree, strings) = whole_settings(&in_theme(theme), Locale::En, EVERYTHING, Vec::new());
        let rows = info_rects(&tree, &strings);
        let lines = dividers(&tree, theme);
        let before: Vec<&Rect> = lines
            .iter()
            .filter(|line| line.bottom() <= rows[0].top() + 0.01)
            .collect();
        assert_eq!(
            before.len(),
            lines.len(),
            "{theme:?}: a band below the first row"
        );
        let last = lines.last().expect("a band");
        assert!((last.bottom() - rows[0].top()).abs() < 0.01, "{theme:?}");
    }
}

/// A click on each opening row reports it as opened by the pointer; Enter
/// on it, and an accessibility click, report it as opened without.
#[test]
fn a_press_on_each_info_row_reports_it() {
    let rows = [
        InfoRow::Story,
        InfoRow::Maker,
        InfoRow::Version,
        InfoRow::Licences,
    ];
    for (index, row) in rows.into_iter().enumerate() {
        let mut screen = Screen::new(Locale::En, UserSettings::default());
        let tree = screen.pass(Vec::new());
        let name = screen.label(OPENING_ROWS[index]);
        let at = rect_of(&tree, &name).center();
        let (outs, _) = screen.click(at);
        let opened: Vec<_> = outs.iter().filter_map(|out| out.opened).collect();
        assert_eq!(opened, [(row, true)], "{row:?} by click");
        tab_to_name(&mut screen, &name);
        screen.pass(key(Key::Enter));
        assert_eq!(screen.out.opened, Some((row, false)), "{row:?} by Enter");
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: info_row(row).accesskit_id(),
            data: None,
        };
        screen.pass(vec![egui::Event::AccessKitActionRequest(request)]);
        assert_eq!(screen.out.opened, Some((row, false)), "{row:?} by request");
    }
}

/// A secondary and a middle click on each information row report nothing.
#[test]
fn a_secondary_or_middle_click_on_an_info_row_reports_nothing() {
    for id in OPENING_ROWS {
        for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
            let mut screen = Screen::new(Locale::En, UserSettings::default());
            let tree = screen.pass(Vec::new());
            let at = rect_of(&tree, &screen.label(id)).center();
            let event = |pressed| egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut outs = Vec::new();
            for events in [
                vec![egui::Event::PointerMoved(at)],
                vec![event(true)],
                vec![event(false)],
            ] {
                screen.pass(events);
                outs.push(screen.out.opened);
            }
            assert_eq!(outs, [None, None, None], "{id} {button:?}");
        }
    }
}

/// In the pseudo locale, at the window's one width (its narrowest), each
/// of the four information rows keeps every text painted on it inside it:
/// nothing runs past the row's end or onto the next row.
#[test]
fn the_info_rows_fit_in_the_pseudo_locale_at_the_narrowest_width() {
    let (tree, strings) = whole_settings(&themed(), Locale::Pseudo, EVERYTHING, Vec::new());
    let rows = info_rects(&tree, &strings);
    for row in rows {
        assert!(row.right() <= size::WINDOW_WIDTH + 0.5, "{row:?}");
        let mut texts = 0;
        each_shape(&tree, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                let at = text.galley.rect.translate(text.pos.to_vec2());
                if at.intersects(row.shrink(1.0)) {
                    texts += 1;
                    assert!(row.expand(0.5).contains_rect(at), "{at:?} out of {row:?}");
                }
            }
        });
        assert!(texts > 0, "{row:?}: nothing painted");
    }
}

/// Tabs until the node named `name` has the focus; panics after 12.
fn tab_to_name(screen: &mut Screen, name: &str) {
    for _ in 0..12 {
        if screen.tab().as_deref() == Some(name) {
            return;
        }
    }
    panic!("Tab never reached {name}");
}

/// A held Enter on a focused row opens it once: its repeats report
/// nothing.
#[test]
fn a_held_enter_on_an_info_row_opens_once() {
    let mut screen = Screen::new(Locale::En, UserSettings::default());
    screen.pass(Vec::new());
    let name = screen.label(info_view::VERSION_ID);
    tab_to_name(&mut screen, &name);
    let enter = |repeat| {
        vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    let mut opened = Vec::new();
    for repeat in [false, true, true, true] {
        screen.pass(enter(repeat));
        opened.extend(screen.out.opened);
    }
    assert_eq!(opened, [(InfoRow::Version, false)]);
}

#[test]
fn a_divider_stands_between_groups_and_never_first_or_last() {
    let contexts = contexts();
    for theme in THEMES {
        for locale in Locale::SHIPPED {
            let ctx = context_of(&contexts, theme);
            let (tree, strings) = whole_settings(ctx, locale, EVERYTHING, Vec::new());
            assert_dividers(&tree, &strings, EVERYTHING, theme);
            // Nothing above the first line but the first group, and the
            // last stands above the information rows, the list's last.
            let lines = dividers(&tree, theme);
            let first = header_rect(&tree, &strings, CAMERA_ID);
            let story = rect_of(&tree, &strings.label(STORY_ID));
            assert!(lines.iter().all(|line| line.top() > first.bottom()));
            assert!(lines.iter().all(|line| line.bottom() <= story.top()));
        }
    }
}

const THEMES: [egui::Theme; 2] = [egui::Theme::Light, egui::Theme::Dark];

/// One context per theme, for tests that lay out many cases with no
/// events: a fresh context loads the fonts, which costs far more than a
/// layout.
fn contexts() -> [egui::Context; 2] {
    THEMES.map(in_theme)
}

/// The context of [`contexts`] in `theme`.
fn context_of(contexts: &[egui::Context; 2], theme: egui::Theme) -> &egui::Context {
    match theme {
        egui::Theme::Light => &contexts[0],
        egui::Theme::Dark => &contexts[1],
    }
}

/// Every combination of language, shown groups and theme.
fn cases() -> Vec<(Locale, Optional, egui::Theme)> {
    let cameras = [
        None,
        Some((true, false)),
        Some((true, true)),
        // A section with no rows counts only when its note stands.
        Some((false, true)),
        Some((false, false)),
    ];
    let mut cases = Vec::new();
    for locale in Locale::SHIPPED {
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
                    cases.extend(THEMES.map(|theme| (locale, optional, theme)));
                }
            }
        }
    }
    cases
}

#[test]
fn the_divider_count_follows_the_shown_groups() {
    let contexts = contexts();
    for (locale, optional, theme) in cases() {
        let ctx = context_of(&contexts, theme);
        let (tree, strings) = whole_settings(ctx, locale, optional, Vec::new());
        assert_dividers(&tree, &strings, optional, theme);
    }
}

/// The groups shown at their fullest: covering off adds the face-lost
/// note to everything else.
const FULLEST: Optional = Optional {
    covering: Covering::Off,
    ..EVERYTHING
};

/// The bands of each case, laid out one after another in `ctx`.
fn bands_in_turn(ctx: &egui::Context, cases: &[(Locale, Optional, egui::Theme)]) -> Vec<Vec<Rect>> {
    cases
        .iter()
        .map(|&(locale, optional, theme)| {
            let (tree, _) = whole_settings(ctx, locale, optional, Vec::new());
            dividers(&tree, theme)
        })
        .collect()
}

/// The tests above reuse one context per theme; what that context keeps
/// from earlier passes must not change a later one. Compared: every case of
/// one theme laid out in forward against reverse order, and the fullest case
/// of every language, in both themes, against a fresh context.
#[test]
fn a_reused_context_lays_cases_out_as_in_the_other_order_and_the_fullest_as_a_fresh_one() {
    // What a reused context carries from one pass to the next is egui's
    // memory of sizes and scroll, which the words and the shown groups
    // change and the theme's colours do not: one theme covers the order.
    let contexts = contexts();
    let theme = THEMES[0];
    let cases: Vec<_> = cases().into_iter().filter(|case| case.2 == theme).collect();
    let forward = bands_in_turn(context_of(&contexts, theme), &cases);
    let reversed: Vec<_> = cases.iter().rev().copied().collect();
    let mut backward = bands_in_turn(&in_theme(theme), &reversed);
    backward.reverse();
    for ((case, one), other) in cases.iter().zip(&forward).zip(&backward) {
        assert_eq!(one, other, "{case:?}");
    }
    for theme in THEMES {
        for locale in Locale::SHIPPED {
            let case = [(locale, FULLEST, theme)];
            let fresh = bands_in_turn(&in_theme(theme), &case);
            let reused = bands_in_turn(context_of(&contexts, theme), &case);
            assert_eq!(fresh, reused, "{locale:?} {theme:?}");
        }
    }
}

/// The frame [`whole_settings`] lays the list out in is high enough: the
/// copyright line, the list's last, ends at least a row's vertical padding
/// above its bottom. The line's own row adds only its lower padding below
/// it, so the list ends inside the frame. A longer list would scroll, and a
/// scroll bar fades in over passes, which a reused context would carry from
/// one case into the next.
#[test]
fn no_language_s_list_reaches_the_bottom_of_the_test_s_frame() {
    let contexts = contexts();
    let bound = WHOLE_SETTINGS_HIGH - info_view::ROW.sum().y;
    for theme in THEMES {
        for locale in Locale::SHIPPED {
            let ctx = context_of(&contexts, theme);
            let (tree, strings) = whole_settings(ctx, locale, FULLEST, Vec::new());
            let text = strings.label(info_view::COPYRIGHT_ID);
            let lines: Vec<Rect> = tree
                .nodes
                .iter()
                .filter(|node| node.role() == Role::Label && node.value() == Some(text.as_str()))
                .map(bounds)
                .collect();
            let [line] = lines[..] else {
                panic!("{locale:?} {theme:?}: {} copyright lines", lines.len());
            };
            let end = line.bottom();
            assert!(
                end <= bound,
                "{locale:?} {theme:?}: ends at {end}, over {bound}"
            );
        }
    }
}

/// Drawn narrower than the window, each band still spans the list from edge
/// to edge.
#[test]
fn the_band_spans_the_lists_full_width() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for locale in Locale::SHIPPED {
            let mut screen = Screen::new(locale, UserSettings::default());
            screen.ctx.set_theme(theme);
            let width = size::WINDOW_WIDTH - 100.0;
            let tree = screen.pass_within(width);
            let about = rect_of(&tree, &screen.label(STORY_ID));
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
        .flat_map(|theme| Locale::SHIPPED.map(|locale| (theme, locale)));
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
            MARGIN_ID,
            LANGUAGE_ID,
            AUTO_UPDATE_ID,
            OPENING_ROWS[0],
            OPENING_ROWS[1],
            OPENING_ROWS[2],
        ]
        .into_iter()
        .map(|id| Some(strings.label(id)))
        .collect();
        let order: Vec<Option<String>> = expected
            .iter()
            .map(|_| {
                whole_settings(&ctx, locale, EVERYTHING, key(Key::Tab));
                let (tree, _) = whole_settings(&ctx, locale, EVERYTHING, Vec::new());
                focus_name(&tree)
            })
            .collect();
        assert_eq!(order, expected, "{locale:?}");
    }
}

#[test]
fn no_divider_stands_inside_a_group() {
    let contexts = contexts();
    let cases = THEMES
        .into_iter()
        .flat_map(|theme| Locale::SHIPPED.map(|locale| (theme, locale)));
    for (theme, locale) in cases {
        let ctx = context_of(&contexts, theme);
        let (tree, strings) = whole_settings(ctx, locale, EVERYTHING, Vec::new());
        let lines = dividers(&tree, theme);
        assert_eq!(lines.len(), blocks(EVERYTHING).len(), "{locale:?}");
        // Header to rows, row to row, rows to notes.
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
    }
}
