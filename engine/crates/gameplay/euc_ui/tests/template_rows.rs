//! Template parts, keyed lists and conditions (UI-44).

use euc_ecs::{Component, Entity, Resource, World, WorldDesc};
use euc_reflect::Reflect;
use euc_ui::{
    Button, ExtractStats, KeyedRows, Panel, ReactiveCx, RowKey, ScreenLayer, TemplateProps, Text,
    TextSource, UiBindings, UiError, UiFrameInput, UiNodeId, UiRootDesc, UiTemplate, UiTree,
    WidgetFactory, MAX_LIVE_NODES,
};

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Thing {
    id: i32,
    name: String,
    count: i32,
    tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Bag {
    title: String,
    items: Vec<Thing>,
    selected: Option<i32>,
}
impl Component for Bag {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Feed {
    lines: Vec<String>,
    open: bool,
}
impl Resource for Feed {}

fn thing(id: i32, count: i32) -> Thing {
    Thing {
        id,
        name: format!("thing{id}"),
        count,
        tags: Vec::new(),
    }
}

struct Set {
    world: World,
    pawn: Entity,
    ui: UiTree,
    cx: ReactiveCx,
    root: UiNodeId,
    bindings: UiBindings,
}

impl Set {
    fn new(template: &str, layer: ScreenLayer, items: Vec<Thing>) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Bag>();
        world.register_reflect_resource::<Feed>();
        world.insert_resource(Feed {
            lines: Vec::new(),
            open: false,
        });
        let pawn = world.spawn();
        let bag = Bag {
            title: "Bag".into(),
            items,
            selected: None,
        };
        world.insert(pawn, bag).unwrap();
        let template = UiTemplate::from_ron(template).unwrap();
        template.check(&world).unwrap();
        // The text form loses nothing.
        assert_eq!(UiTemplate::from_ron(&template.to_ron()).unwrap(), template);
        let mut ui = UiTree::new(UiRootDesc {
            width: 320.0,
            height: 180.0,
            scale: 1.0,
        });
        let (_, screen) = ui.push_screen(layer);
        let props = TemplateProps::default().entity("pawn", pawn);
        let (root, bindings) = template
            .instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)
            .unwrap();
        let mut set = Self {
            world,
            pawn,
            ui,
            cx: ReactiveCx::new(),
            root,
            bindings,
        };
        set.frame();
        set
    }

    /// One frame: a tick of the world, an extract and an update.
    fn frame(&mut self) -> ExtractStats {
        self.world.run_schedule();
        let stats = self.extract();
        self.ui.update(&mut self.cx, &UiFrameInput::default());
        stats
    }

    fn extract(&mut self) -> ExtractStats {
        self.bindings
            .extract(&self.world, &mut self.ui, &mut self.cx)
    }

    fn bag(&mut self) -> &mut Bag {
        self.world.get_mut::<Bag>(self.pawn).unwrap()
    }

    fn texts(&self) -> Vec<String> {
        fn walk(ui: &UiTree, node: UiNodeId, out: &mut Vec<String>) {
            out.extend(ui.widget_as::<Text>(node).map(|t| match &t.text {
                TextSource::Raw(text) => text.clone(),
                other => format!("{other:?}"),
            }));
            for child in ui.children(node) {
                walk(ui, child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.ui, self.root, &mut out);
        out
    }
}

const LIST: &str = r#"UiTemplate(root: (widget: "Panel", children: [
    (widget: "Button",
     each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
     bind: [(prop: "label", source: Item(name: "it", path: "name"))]),
]))"#;

fn labels(set: &Set) -> Vec<String> {
    let rows = set.ui.children(set.root);
    rows.iter().map(|r| set.ui.label(*r).unwrap()).collect()
}

#[test]
fn rows_follow_a_list_by_key() {
    let mut set = Set::new(
        LIST,
        ScreenLayer::Menu,
        vec![thing(1, 1), thing(2, 1), thing(3, 1)],
    );
    assert_eq!(labels(&set), ["thing1", "thing2", "thing3"]);
    let old = set.ui.children(set.root);

    // Reversed, one gone, one new: the rows that stay are the same widgets.
    set.bag().items = vec![thing(3, 1), thing(4, 1), thing(1, 1)];
    let stats = set.frame();
    assert_eq!((stats.built, stats.removed, stats.cut), (1, 1, 0));
    assert_eq!(labels(&set), ["thing3", "thing4", "thing1"]);
    let new = set.ui.children(set.root);
    assert_eq!((new[0], new[2]), (old[2], old[0]));
    assert!(!set.ui.is_alive(old[1]));
    // They are laid out in the new order too.
    let y = |n: UiNodeId| set.ui.layout_rect(n).unwrap().y;
    assert!(y(new[0]) < y(new[1]) && y(new[1]) < y(new[2]));

    // A changed element changes its own row only.
    set.bag().items[1].name = "renamed".into();
    let stats = set.frame();
    assert_eq!((stats.built, stats.removed, stats.written), (0, 0, 1));
    assert_eq!(labels(&set), ["thing3", "renamed", "thing1"]);

    // A key given twice has two rows, each found again.
    set.bag().items = vec![thing(7, 1), thing(7, 1), thing(3, 1)];
    set.frame();
    let twice = set.ui.children(set.root);
    assert_eq!(twice.len(), 3);
    set.bag().items.rotate_right(1);
    set.frame();
    let turned = set.ui.children(set.root);
    assert_eq!(turned, [twice[2], twice[0], twice[1]]);
}

#[test]
fn removing_the_component_empties_the_list() {
    let mut set = Set::new(LIST, ScreenLayer::Hud, vec![thing(1, 1)]);
    let bag = set.bag().clone();
    set.frame();
    set.world.remove::<Bag>(set.pawn).unwrap();
    set.frame();
    assert!(labels(&set).is_empty());
    set.world.insert(set.pawn, bag).unwrap();
    set.frame();
    assert_eq!(labels(&set), ["thing1"]);
    set.frame();
    set.world.despawn(set.pawn).unwrap();
    set.frame();
    assert!(labels(&set).is_empty());
}

#[test]
fn an_unchanged_list_costs_no_reads() {
    let items = (0..50).map(|i| thing(i, 1)).collect();
    let mut set = Set::new(LIST, ScreenLayer::Hud, items);
    set.frame();
    let layouts = set.ui.stats().layouts;
    let stats = set.frame();
    assert_eq!((stats.read, stats.written, stats.built), (0, 0, 0));
    assert_eq!(set.ui.stats().layouts, layouts);
}

#[test]
fn rows_sit_between_their_siblings() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", props: {"text": Raw("first")}),
            (widget: "Text", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "a", key: Some("id"))),
             bind: [(prop: "text", source: Item(name: "a", path: "id"), kind: Some(Text))]),
            (widget: "Text", each: Some((source: Resource(path: "Feed.lines"), item: "b")),
             bind: [(prop: "text", source: Item(name: "b"))]),
            (widget: "Text", when: Some((source: Resource(path: "Feed.open"))), props: {"text": Raw("open")}),
            (widget: "Text", props: {"text": Raw("last")}),
            (widget: "Text", when: Some((source: Resource(path: "Feed.open"), test: No)), props: {"text": Raw("shut")}),
        ]))"#,
        ScreenLayer::Hud,
        Vec::new(),
    );
    assert_eq!(set.texts(), ["first", "last", "shut"]);
    set.world.resource_mut::<Feed>().unwrap().lines = vec!["x".into(), "y".into()];
    set.world.resource_mut::<Feed>().unwrap().open = true;
    set.frame();
    assert_eq!(set.texts(), ["first", "x", "y", "open", "last"]);
    set.bag().items = vec![thing(1, 1), thing(2, 1)];
    set.frame();
    assert_eq!(set.texts(), ["first", "1", "2", "x", "y", "open", "last"]);
    set.world.resource_mut::<Feed>().unwrap().lines.clear();
    set.bag().items.reverse();
    set.frame();
    assert_eq!(set.texts(), ["first", "2", "1", "open", "last"]);
}

#[test]
fn focus_survives_a_reorder_and_moves_on_when_its_row_goes() {
    let items = vec![thing(1, 1), thing(2, 1), thing(3, 1)];
    let mut set = Set::new(LIST, ScreenLayer::Menu, items);
    let rows = set.ui.children(set.root);
    assert!(set.ui.focus(rows[1]));
    set.bag().items = vec![thing(2, 1), thing(3, 1), thing(1, 1)];
    set.frame();
    assert_eq!(set.ui.focused(), Some(rows[1]));

    let focus = |set: &Set| set.ui.focused().map(|f| set.ui.label(f).unwrap());
    // Its row goes: the one now in its place, then the last, then none.
    set.bag().items.remove(0);
    set.frame();
    assert_eq!(focus(&set).as_deref(), Some("thing3"));
    assert!(set.ui.focus(rows[0]));
    set.bag().items = vec![thing(3, 1)];
    set.frame();
    assert_eq!(focus(&set).as_deref(), Some("thing3"));
    set.bag().items.clear();
    set.frame();
    assert_eq!(focus(&set), None);
}

#[test]
fn focus_under_a_modal_survives_row_changes() {
    let items = vec![thing(1, 1), thing(2, 1), thing(3, 1)];
    let mut set = Set::new(LIST, ScreenLayer::Menu, items);
    let rows = set.ui.children(set.root);
    assert!(set.ui.focus(rows[1]));
    let (modal, over) = set.ui.push_screen(ScreenLayer::Modal);
    let ok = set
        .ui
        .insert(over, Button::new(TextSource::Raw("OK".into())))
        .unwrap();
    assert!(set.ui.focus(ok));
    // The row under the dialog goes, and new widgets take its place in memory.
    set.bag().items = vec![thing(1, 1), thing(3, 1), thing(4, 1), thing(5, 1)];
    set.frame();
    assert_eq!(set.ui.focused(), Some(ok));
    set.ui.pop_screen(modal);
    assert_eq!(set.ui.focused(), Some(rows[2]), "the row now in its place");

    // A plain removal under a dialog leaves no focus, not another widget's.
    let (modal, _) = set.ui.push_screen(ScreenLayer::Modal);
    set.ui.remove(rows[2]);
    set.ui
        .insert(set.root, Button::new(TextSource::Raw("new".into())))
        .unwrap();
    set.ui.pop_screen(modal);
    assert_eq!(set.ui.focused(), None);
}

#[test]
fn focus_stays_when_a_screen_that_covers_nothing_opens() {
    let items = (1..=4).map(|id| thing(id, 1)).collect();
    let mut set = Set::new(LIST, ScreenLayer::Menu, items);
    let rows = set.ui.children(set.root);
    assert!(set.ui.focus(rows[0]));
    // A HUD over the menu covers nothing, so the player goes on using the menu.
    set.ui.push_screen(ScreenLayer::Hud);
    assert_eq!(set.ui.focused(), Some(rows[0]));
    assert!(set.ui.focus(rows[3]));
    set.bag().items.remove(0);
    set.frame();
    assert_eq!(set.ui.focused(), Some(rows[3]));

    // Nor does a menu that opens, and closes, under a dialog.
    let mut set = Set::new(
        LIST,
        ScreenLayer::Modal,
        (1..=4).map(|id| thing(id, 1)).collect(),
    );
    let rows = set.ui.children(set.root);
    assert!(set.ui.focus(rows[0]));
    let (menu, _) = set.ui.push_screen(ScreenLayer::Menu);
    assert_eq!(set.ui.focused(), Some(rows[0]));
    assert!(set.ui.focus(rows[3]));
    set.bag().items.remove(0);
    set.frame();
    assert_eq!(set.ui.focused(), Some(rows[3]));
    set.ui.pop_screen(menu);
    assert_eq!(set.ui.focused(), Some(rows[3]));

    // Closing a screen that another covers leaves the top one's focus alone.
    let (under, _) = set.ui.push_screen(ScreenLayer::Modal);
    let (_, over) = set.ui.push_screen(ScreenLayer::Modal);
    let ok = Button::new(TextSource::Raw("OK".into()));
    let ok = set.ui.insert(over, ok).unwrap();
    assert!(set.ui.focus(ok));
    set.ui.pop_screen(under);
    assert_eq!(set.ui.focused(), Some(ok));
}

#[test]
fn many_readers_copy_a_value_once() {
    // Every row asks about the component and a resource, and inner rows about the outer element.
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Panel", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
             when: Some((source: Component(entity: "pawn", path: "Bag.title"))),
             children: [
                (widget: "Text", bind: [(prop: "text", source: Item(name: "it", path: "name"))]),
                (widget: "Text", when: Some((source: Resource(path: "Feed.open"), test: No)),
                 bind: [(prop: "text", source: Component(entity: "pawn", path: "Bag.title"))]),
             ]),
        ]))"#,
        ScreenLayer::Hud,
        (0..50).map(|id| thing(id, 1)).collect(),
    );
    set.frame();
    // Nothing written: the resource, once, for 50 conditions.
    let stats = set.frame();
    assert_eq!((stats.fetched, stats.read), (1, 50));
    // The component too, for the list, 50 conditions and 50 bindings.
    set.bag().items[3].name = "new".into();
    let stats = set.frame();
    assert_eq!((stats.fetched, stats.read), (2, 152));
    assert_eq!(stats.written, 1);
}

#[test]
fn a_row_the_game_removes_leaves_the_rest_in_order() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
             bind: [(prop: "text", source: Item(name: "it", path: "name"))]),
            (widget: "Text", props: {"text": Raw("last")}),
        ]))"#,
        ScreenLayer::Hud,
        vec![thing(1, 1), thing(2, 1)],
    );
    set.ui.remove(set.ui.children(set.root)[0]);
    set.bag().items.push(thing(3, 1));
    set.frame();
    assert_eq!(set.texts(), ["thing2", "thing3", "last"]);
}

#[test]
fn nested_lists() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Panel", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
             children: [
                (widget: "Text", bind: [(prop: "text", source: Index(name: "it"), kind: Some(Text))]),
                (widget: "Text", each: Some((source: Item(name: "it", path: "tags"), item: "tag")),
                 when: Some((source: Item(name: "it", path: "count"), test: Above(0.0))),
                 bind: [(prop: "text", source: Item(name: "tag"))]),
                (widget: "Text", bind: [(prop: "text", source: Item(name: "it", path: "name"))]),
            ]),
        ]))"#,
        ScreenLayer::Hud,
        vec![
            Thing {
                tags: vec!["a".into(), "b".into()],
                ..thing(1, 1)
            },
            thing(2, 1),
        ],
    );
    assert_eq!(set.texts(), ["0", "a", "b", "thing1", "1", "thing2"]);
    set.bag().items[1].tags.push("c".into());
    let stats = set.frame();
    assert_eq!(stats.built, 1);
    set.bag().items.reverse();
    set.frame();
    assert_eq!(set.texts(), ["0", "c", "thing2", "1", "a", "b", "thing1"]);
    // The inner rows may ask about the outer element.
    set.bag().items[1].count = 0;
    set.frame();
    assert_eq!(set.texts(), ["0", "c", "thing2", "1", "thing1"]);

    // A tag's row, and through its parent the row around it.
    let texts = set.ui.children(set.ui.children(set.root)[0]);
    let tag = set.bindings.row(&set.ui, texts[1]).unwrap();
    assert_eq!((tag.item.as_str(), tag.index), ("tag", 0));
    let outer = set.ui.parent(tag.node).unwrap();
    let it = set.bindings.row(&set.ui, outer).unwrap();
    assert_eq!((it.item.as_str(), it.key), ("it", RowKey::Int(2)));
    assert_eq!(set.bindings.row(&set.ui, set.root), None);
}

#[test]
fn nested_lists_stop_at_the_live_limit() {
    let tags: Vec<String> = (0..1000).map(|t| t.to_string()).collect();
    let items = (0..40)
        .map(|i| Thing {
            tags: tags.clone(),
            ..thing(i, 1)
        })
        .collect();
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Panel", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
             children: [(widget: "Panel", each: Some((source: Item(name: "it", path: "tags"), item: "tag")))]),
        ]))"#,
        ScreenLayer::Hud,
        items,
    );
    let stats = set.extract();
    assert_eq!(1 + 40 + 40_000 - stats.cut, MAX_LIVE_NODES);
    // Room given back is used.
    set.bag().items.truncate(2);
    let stats = set.frame();
    assert_eq!(stats.cut, 0);
    let rows = set.ui.children(set.root);
    assert!(rows.iter().all(|r| set.ui.children(*r).len() == 1000));
}

#[test]
fn when_builds_and_removes() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", props: {"text": Raw("yes")}, when: Some((source: Component(entity: "pawn", path: "Bag.selected")))),
            (widget: "Text", props: {"text": Raw("two")}, when: Some((source: Component(entity: "pawn", path: "Bag.selected"), test: Is(Int(2))))),
            (widget: "Text", props: {"text": Raw("not two")}, when: Some((source: Component(entity: "pawn", path: "Bag.selected"), test: Not(Int(2))))),
            (widget: "Text", props: {"text": Raw("over 1")}, when: Some((source: Component(entity: "pawn", path: "Bag.selected"), test: Above(1.0)))),
            (widget: "Text", props: {"text": Raw("under 1")}, when: Some((source: Component(entity: "pawn", path: "Bag.selected"), test: Below(1.0)))),
            (widget: "Text", props: {"text": Raw("empty")}, when: Some((source: Component(entity: "pawn", path: "Bag.items"), test: No))),
            (widget: "Text", props: {"text": Raw("titled")}, when: Some((source: Component(entity: "pawn", path: "Bag.title"), test: Is(Raw("Bag"))))),
        ]))"#,
        ScreenLayer::Hud,
        Vec::new(),
    );
    assert_eq!(set.texts(), ["not two", "empty", "titled"]);
    set.bag().selected = Some(2);
    set.frame();
    assert_eq!(set.texts(), ["yes", "two", "over 1", "empty", "titled"]);
    set.bag().selected = Some(0);
    set.bag().items.push(thing(1, 1));
    set.bag().title = "Box".into();
    set.frame();
    assert_eq!(set.texts(), ["not two", "under 1"]);
    // Nothing there at all is empty too.
    set.world.remove::<Bag>(set.pawn).unwrap();
    set.frame();
    assert_eq!(set.texts(), ["not two", "empty"]);
}

#[test]
fn when_filters_rows() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"), max: 2)),
             when: Some((source: Item(name: "it", path: "count"), test: Above(0.0))),
             bind: [(prop: "text", source: Index(name: "it"), kind: Some(Text))]),
        ]))"#,
        ScreenLayer::Hud,
        vec![thing(1, 0), thing(2, 1), thing(3, 0), thing(4, 1)],
    );
    // The index is the place in the list, not among the rows shown.
    assert_eq!(set.texts(), ["1", "3"]);
    assert_eq!(set.extract().cut, 0, "a row left out by `when` is not cut");
    set.bag().items[0].count = 5;
    let stats = set.frame();
    assert_eq!(set.texts(), ["0", "1"]);
    assert_eq!((stats.built, stats.removed, stats.cut), (1, 1, 1));
}

#[test]
fn a_node_built_later_reads_unchanged_values() {
    let mut set = Set::new(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", when: Some((source: Resource(path: "Feed.open"))),
             bind: [(prop: "text", source: Component(entity: "pawn", path: "Bag.title"))]),
        ]))"#,
        ScreenLayer::Hud,
        Vec::new(),
    );
    for _ in 0..3 {
        set.frame();
    }
    assert!(set.texts().is_empty());
    set.world.resource_mut::<Feed>().unwrap().open = true;
    set.frame();
    assert_eq!(set.texts(), ["Bag"]);
}

#[test]
fn a_command_names_its_row() {
    let items = vec![thing(10, 1), thing(20, 1)];
    let mut set = Set::new(LIST, ScreenLayer::Menu, items);
    let rows = set.ui.children(set.root);
    set.ui.focus(rows[1]);
    let command = set.ui.activate_focused().unwrap();
    let row = set.bindings.row(&set.ui, command.node).unwrap();
    assert_eq!(
        (row.index, row.key, row.node),
        (1, RowKey::Int(20), rows[1])
    );
}

#[test]
fn rows_that_come_and_go_do_not_grow_memory() {
    let mut set = Set::new(LIST, ScreenLayer::Hud, vec![thing(0, 1), thing(1, 1)]);
    let mut most = 0;
    for i in 2..200 {
        set.bag().items.remove(0);
        set.bag().items.push(thing(i, 1));
        set.frame();
        assert_eq!(
            labels(&set),
            [format!("thing{}", i - 1), format!("thing{i}")]
        );
        for row in set.ui.children(set.root) {
            most = most.max(set.bindings.signal(row, "label").unwrap().id());
        }
    }
    assert!(most < 4, "{most} signals for two rows");
    assert_eq!(set.bindings.len(), 2);
}

const CARD: &str = r##"UiTemplate(
    parts: {
        "Card": (
            props: {"item": None, "tint": Some(Color("#ff0000")), "head": Some(Raw("head"))},
            root: (widget: "Panel", id: Some("card"), classes: ["card"], children: [
                (slot: Some("top"), children: [(widget: "Text", props: {"text": Prop("head")})]),
                (widget: "Text", props: {"text": Prop("item")}),
                (widget: "Text", bind: [(prop: "text", source: Prop(name: "item", path: "count"), kind: Some(Text))],
                 when: Some((source: Prop(name: "item", path: "count"), test: Above(1.0)))),
                (slot: Some("children")),
            ]),
        ),
        "Named": (
            props: {"item": None},
            root: (part: Some("Card"), classes: ["named"], bind: [(prop: "item", source: Prop(name: "item"))], children: [
                (widget: "Text", bind: [(prop: "text", source: Prop(name: "item", path: "name"))]),
                (slot: Some("children")),
            ]),
        ),
    },
    root: (widget: "Panel", children: [
        (part: Some("Named"), id: Some("mine"), classes: ["row"],
         each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
         bind: [(prop: "item", source: Item(name: "it"))],
         children: [(widget: "Text", bind: [(prop: "text", source: Item(name: "it", path: "id"), kind: Some(Text))])]),
    ]),
)"##;

#[test]
fn parts_take_props_constants_and_bindings() {
    let set = Set::new(CARD, ScreenLayer::Hud, vec![thing(1, 1), thing(2, 3)]);
    // A whole element is no text, so the second line is empty; a count shows above 1.
    assert_eq!(
        set.texts(),
        ["head", "", "thing1", "1", "head", "", "3", "thing2", "2"]
    );
    // The use's id wins and the classes of every level are there.
    assert_eq!(set.ui.find("#mine").len(), 2);
    assert!(set.ui.find("#card").is_empty());
    for class in [".card", ".named", ".row"] {
        assert_eq!(set.ui.find(class).len(), 2, "{class}");
    }
}

#[test]
fn slots_fill_and_fall_back() {
    let part = r#"parts: {"Box": (root: (widget: "Panel", children: [
        (slot: Some("top"), children: [(widget: "Text", props: {"text": Raw("no top")})]),
        (slot: Some("children"), children: [(widget: "Text", props: {"text": Raw("empty")})]),
    ]))}"#;
    let texts = |children: &str| {
        let text = format!(
            r#"UiTemplate({part}, root: (widget: "Panel", children: [(part: Some("Box"), children: [{children}])]))"#
        );
        Set::new(&text, ScreenLayer::Hud, Vec::new()).texts()
    };
    let text = |t: &str| format!(r#"(widget: "Text", props: {{"text": Raw("{t}")}}),"#);
    let top = r#"(widget: "Text", fill: Some("top"), props: {"text": Raw("top")}),"#;
    assert_eq!(texts(""), ["no top", "empty"]);
    assert_eq!(texts(top), ["top", "empty"]);
    // Every child goes to its slot, whatever the order they are written in.
    let mixed = format!("{}{top}{}", text("a"), text("b"));
    assert_eq!(texts(&mixed), ["top", "a", "b"]);
    // A part's use may fill another's slot.
    assert_eq!(
        texts(r#"(part: Some("Box"), children: [])"#),
        ["no top", "no top", "empty"]
    );
}

#[test]
fn a_part_may_reuse_its_callers_item_name() {
    let set = Set::new(
        r#"UiTemplate(
            parts: {"Tags": (props: {"of": None}, root: (widget: "Panel", children: [
                (widget: "Text", each: Some((source: Prop(name: "of", path: "tags"), item: "it")),
                 bind: [(prop: "text", source: Item(name: "it"))], ),
                (slot: Some("children")),
                (widget: "Panel", each: Some((source: Prop(name: "of", path: "tags"), item: "it")), children: [
                    (widget: "Text", bind: [(prop: "text", source: Prop(name: "of", path: "name"))]),
                ]),
            ]))},
            root: (widget: "Panel", children: [
                (part: Some("Tags"), each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it")),
                 bind: [(prop: "of", source: Item(name: "it"))],
                 children: [(widget: "Text", bind: [(prop: "text", source: Item(name: "it", path: "id"), kind: Some(Text))])]),
            ]),
        )"#,
        ScreenLayer::Hud,
        vec![Thing {
            tags: vec!["a".into(), "b".into()],
            ..thing(5, 1)
        }],
    );
    assert_eq!(set.texts(), ["a", "b", "5", "thing5", "thing5"]);
}

#[test]
fn over_is_a_path_in_the_same_element_or_prop() {
    let template = |over: &str| {
        format!(
            r#"UiTemplate(
                parts: {{"Bar": (props: {{"of": None}}, root: (widget: "Meter",
                    bind: [(prop: "value", source: Prop(name: "of", path: "count"), over: Some("{over}"))]))}},
                root: (widget: "Panel", children: [
                    (part: Some("Bar"), each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it")),
                     bind: [(prop: "of", source: Item(name: "it"))]),
                ]))"#
        )
    };
    let set = Set::new(&template("id"), ScreenLayer::Hud, vec![thing(4, 1)]);
    let bar = set.ui.children(set.root)[0];
    let meter = set.ui.widget_as::<euc_ui::Meter>(bar).unwrap();
    assert_eq!(meter.value, 0.25);
}

#[test]
fn bad_parts_are_errors_not_panics() {
    let part = |parts: &str, root: &str| format!("UiTemplate(parts: {{{parts}}}, root: {root})");
    let card = r#""Card": (props: {"a": None, "b": Some(Int(1))}, root: (widget: "Panel", children: [(slot: Some("children"))]))"#;
    let used = |fields: &str| {
        part(
            card,
            &format!(r#"(widget: "Panel", children: [(part: Some("Card"), {fields})])"#),
        )
    };
    let given = r#"props: {"a": Int(1)}"#;
    UiTemplate::from_ron(&used(given)).unwrap();
    let each = r#"each: Some((source: Resource(path: "Feed.lines"), item: "it"))"#;
    let item = r#"bind: [(prop: "text", source: Item(name: "it"))]"#;
    let bad = [
        // Parts and their props.
        (used(""), "needs `a`"),
        (used(r#"props: {"a": Int(1), "c": Int(1)}"#), "no prop `c`"),
        (
            used(&format!(
                r#"{given}, bind: [(prop: "a", source: Resource(path: "Feed.open"))]"#
            )),
            "more than once",
        ),
        (used(&format!(r#"{given}, widget: "Panel""#)), "not both"),
        (
            used(&format!(
                r#"{given}, children: [(widget: "Text", fill: Some("x"))]"#
            )),
            "no slot `x`",
        ),
        (part("", r#"(part: Some("Gone"))"#), "no part is called"),
        (
            part(
                r#""A": (root: (part: Some("B"))), "B": (root: (part: Some("A")))"#,
                r#"(widget: "Panel")"#,
            ),
            "uses itself",
        ),
        (
            part(r#""A": (root: (slot: Some("s")))"#, r#"(widget: "Panel")"#),
            "the root is a widget",
        ),
        (
            part(
                r#""A": (props: {"p": Some(Prop("q"))}, root: (widget: "Text"))"#,
                r#"(widget: "Panel")"#,
            ),
            "itself a Prop",
        ),
        (
            part(
                r#""A": (root: (widget: "Text", props: {"text": Prop("q")}))"#,
                r#"(widget: "Panel")"#,
            ),
            "no prop `q`",
        ),
        (
            part(
                r#""A": (root: (widget: "Panel", children: [(slot: Some("s")), (slot: Some("s"))]))"#,
                r#"(widget: "Panel")"#,
            ),
            "twice",
        ),
        (
            part(
                r#""A": (root: (widget: "Panel", children: [(slot: Some("s"), id: Some("x"))]))"#,
                r#"(widget: "Panel")"#,
            ),
            "only `slot`",
        ),
        (
            part(
                r#""A": (root: (widget: "Panel", children: [(slot: Some("s"), children: [(slot: Some("t"))])]))"#,
                r#"(part: Some("A"), children: [(widget: "Text", fill: Some("s")), (widget: "Text", fill: Some("t"))])"#,
            ),
            "inside another slot",
        ),
        // Outside a part.
        (
            r#"UiTemplate(root: (widget: "Panel", children: [(slot: Some("s"))]))"#.into(),
            "not in a part",
        ),
        (
            r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Text", fill: Some("s"))]))"#
                .into(),
            "`fill` is for",
        ),
        (
            r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Prop(name: "p"))]))"#
                .into(),
            "only in a part",
        ),
        // Lists and conditions.
        (
            format!(r#"UiTemplate(root: (widget: "Text", {each}))"#),
            "the root cannot",
        ),
        (
            format!(r#"UiTemplate(root: (widget: "Text", {item}))"#),
            "names its item `it`",
        ),
        (
            format!(
                r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Panel", {each}, children: [(widget: "Text", {each})])]))"#
            ),
            "a name of its own",
        ),
        (
            r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Text", each: Some((source: Resource(path: "Feed.lines"), item: "it", max: 0)))]))"#.into(),
            "shows nothing",
        ),
        (
            r##"UiTemplate(root: (widget: "Panel", children: [(widget: "Text", when: Some((source: Resource(path: "Feed.open"), test: Is(Color("#fff")))))]))"##.into(),
            "compares with",
        ),
        (
            r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Text", when: Some((source: Resource(path: "Feed.open"), tset: No)))]))"#.into(),
            "tset",
        ),
    ];
    for (text, says) in bad {
        match UiTemplate::from_ron(&text) {
            Err(UiError::Template(err)) => assert!(err.contains(says), "{text}\n{err}"),
            other => panic!("{text}\n{other:?}"),
        }
    }

    // Parts that double at every level stop at the limit, and at once.
    let mut parts = r#""P0": (root: (widget: "Panel")),"#.to_string();
    for i in 1..30 {
        let inner = format!(r#"(part: Some("P{}"))"#, i - 1);
        parts += &format!(r#""P{i}": (root: (widget: "Panel", children: [{inner}, {inner}])),"#);
    }
    let text = part(&parts, r#"(widget: "Panel")"#);
    assert!(UiTemplate::from_ron(&text).is_err());

    // What fails when a row is built fails when the template is.
    let mut ui = UiTree::new(UiRootDesc {
        width: 320.0,
        height: 180.0,
        scale: 1.0,
    });
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    for row in [
        r#"widget: "Gizmo""#,
        r#"widget: "Text", children: [(widget: "Text")]"#,
        r#"widget: "Text", props: {"text": Prop("nobody")}"#,
        r#"widget: "Text", props: {"color": Color("red-ish")}"#,
    ] {
        let text = format!(
            r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Panel", {each}, children: [({row})])]))"#
        );
        let built = UiTemplate::from_ron(&text).unwrap().instantiate(
            &mut ui,
            screen,
            &WidgetFactory::standard(),
            &TemplateProps::default(),
        );
        assert!(built.is_err(), "{row}");
        assert!(ui.children(screen).is_empty());
    }
}

#[test]
fn check_types_lists_and_conditions() {
    let set = Set::new(LIST, ScreenLayer::Hud, Vec::new());
    let check = |each: &str, row: &str| {
        let text = format!(
            r#"UiTemplate(root: (widget: "Panel", children: [
                (widget: "Text", each: Some((source: Component(entity: "pawn", path: "{each}"), item: "it"{row}),
            ]))"#
        );
        UiTemplate::from_ron(&text).unwrap().check(&set.world)
    };
    check("Bag.items", ")), ").unwrap();
    check("Bag.items", r#", key: Some("id")))"#).unwrap();
    let kind = |kind: &str| {
        format!(
            r#")), bind: [(prop: "text", source: Item(name: "it", path: "name"), kind: Some({kind}))]"#
        )
    };
    check("Bag.items", &kind("Text")).unwrap();
    assert!(matches!(
        check("Bag.title", "))"),
        Err(UiError::BindingType {
            expected: "a list",
            ..
        })
    ));
    assert!(matches!(
        check("Bag.items", &kind("Float")),
        Err(UiError::BindingType { .. })
    ));
    for bad in [
        r#", key: Some("uid")))"#,
        r#")), bind: [(prop: "text", source: Item(name: "it", path: "nam"))]"#,
        r#")), when: Some((source: Component(entity: "pawn", path: "Bag.gone")))"#,
        r#")), when: Some((source: Resource(path: "Nothing.gone")))"#,
    ] {
        assert!(
            matches!(check("Bag.items", bad), Err(UiError::Template(_))),
            "{bad}"
        );
    }
    let text = r#")), when: Some((source: Item(name: "it", path: "name"), test: Above(1.0)))"#;
    assert!(matches!(
        check("Bag.items", text),
        Err(UiError::BindingType { .. })
    ));
    // Lists and conditions name entities as bindings do.
    let named = UiTemplate::from_ron(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Text", each: Some((source: Component(entity: "b", path: "Bag.items"), item: "it"))),
            (widget: "Text", when: Some((source: Component(entity: "a", path: "Bag.title")))),
        ]))"#,
    );
    assert_eq!(named.unwrap().entities(), ["a", "b"]);
}

#[test]
fn keyed_rows_from_code() {
    let mut ui = UiTree::new(UiRootDesc {
        width: 320.0,
        height: 180.0,
        scale: 1.0,
    });
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let list = ui.insert(screen, Panel).unwrap();
    let text = |t: &str| TextSource::Raw(t.to_string());
    let head = ui.insert(list, Text::new(text("head"))).unwrap();
    let foot = ui.insert(list, Text::new(text("foot"))).unwrap();
    let mut rows = KeyedRows::new(list).after(head);
    let make = |ui: &mut UiTree, key: &u32| ui.insert(list, Button::new(text(&key.to_string())));
    rows.sync(&mut ui, [1, 2, 3], make).unwrap();
    let node = |rows: &KeyedRows<u32>, k: u32| rows.node(&k).unwrap();
    let (one, two, three) = (node(&rows, 1), node(&rows, 2), node(&rows, 3));
    assert_eq!(ui.children(list), [head, one, two, three, foot]);
    assert_eq!(rows.key(&ui, two), Some(&2));
    assert_eq!(rows.key(&ui, foot), None);

    assert!(ui.focus(one));
    rows.sync(&mut ui, [3, 2], make).unwrap();
    assert_eq!(ui.children(list), [head, three, two, foot]);
    assert_eq!(ui.focused(), Some(three));

    // A row that cannot be built, or goes somewhere else, is an error and leaves the rest.
    let err = rows.sync(&mut ui, [2, 9, 3, 4], |_, _| Err(UiError::DeadNode));
    assert_eq!(err, Err(UiError::DeadNode));
    assert_eq!(ui.children(list), [head, two, three, foot]);
    assert!(rows
        .sync(&mut ui, [2, 9, 3], |ui, _| ui.insert(screen, Panel))
        .is_err());
    assert_eq!(rows.len(), 2);
    // A row the game removed itself is built again.
    ui.remove(two);
    rows.sync(&mut ui, [2, 3], make).unwrap();
    assert_eq!(ui.children(list), [head, node(&rows, 2), three, foot]);
    ui.remove(list);
    assert!(rows.sync(&mut ui, [1], make).is_err());
    assert!(rows.is_empty());
}

#[test]
fn reorder_takes_only_children() {
    let mut ui = UiTree::new(UiRootDesc {
        width: 320.0,
        height: 180.0,
        scale: 1.0,
    });
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let list = ui.insert(screen, Panel).unwrap();
    let rows: Vec<UiNodeId> = (0..3).map(|_| ui.insert(list, Panel).unwrap()).collect();
    let (a, b, c) = (rows[0], rows[1], rows[2]);
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    let layouts = ui.stats().layouts;
    ui.reorder(list, Some(a), &[b, c]).unwrap();
    ui.update(&mut cx, &UiFrameInput::default());
    assert_eq!(ui.stats().layouts, layouts, "the same order is no work");
    ui.reorder(list, None, &[c]).unwrap();
    assert_eq!(ui.children(list), [c, a, b]);
    ui.reorder(list, Some(b), &[a]).unwrap();
    assert_eq!(ui.children(list), [c, b, a]);
    assert!(ui.reorder(list, None, &[screen]).is_err());
    assert!(ui.reorder(list, None, &[a, a]).is_err());
    assert!(ui.reorder(list, Some(a), &[a]).is_err());
    assert_eq!(ui.children(list), [c, b, a]);
}
