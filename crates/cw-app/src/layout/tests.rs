use super::*;
use eframe::egui::{pos2, vec2};

/// Editor | (Schematic / Pcb), with the ids of the three.
fn three() -> (Layout, [AreaId; 3]) {
    let mut layout = Layout::single(View::Editor);
    let editor = layout.areas()[0].0;
    let schematic = layout.split(editor, Axis::Columns, 0.5).unwrap();
    layout.set_view(schematic, View::Schematic);
    let pcb = layout.split(schematic, Axis::Rows, 0.5).unwrap();
    layout.set_view(pcb, View::Pcb);
    (layout, [editor, schematic, pcb])
}

fn screen() -> Rect {
    Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))
}

fn rect_of(layout: &Layout, id: AreaId) -> Rect {
    layout.place(screen()).areas.iter().find(|a| a.0 == id).unwrap().2
}

#[test]
fn a_split_puts_a_copy_of_the_area_after_it() {
    let mut layout = Layout::single(View::Pcb);
    let first = layout.areas()[0].0;
    let second = layout.split(first, Axis::Columns, 0.25).unwrap();
    assert_eq!(layout.areas(), vec![(first, View::Pcb), (second, View::Pcb)]);
    assert!((rect_of(&layout, first).width() - 250.0).abs() < GAP);
    assert!(rect_of(&layout, second).left() > rect_of(&layout, first).right());
}

#[test]
fn the_areas_tile_the_screen() {
    let (layout, _) = three();
    let placed = layout.place(screen());
    let covered: f32 = placed.areas.iter().map(|a| a.2.area()).sum();
    let borders: f32 = placed.borders.iter().map(|b| b.rect.area()).sum();
    assert!((covered + borders - screen().area()).abs() < 1.0);
    for (i, a) in placed.areas.iter().enumerate() {
        for b in &placed.areas[i + 1..] {
            assert!(!a.2.intersects(b.2));
        }
    }
}

#[test]
fn closing_an_area_gives_its_room_to_its_neighbour() {
    let (mut layout, [editor, schematic, pcb]) = three();
    assert!(layout.close(schematic));
    assert_eq!(layout.areas(), vec![(editor, View::Editor), (pcb, View::Pcb)]);
    assert_eq!(rect_of(&layout, pcb).height(), 800.0);
}

#[test]
fn the_last_area_stays() {
    let mut layout = Layout::single(View::Editor);
    let id = layout.areas()[0].0;
    assert!(!layout.close(id));
    assert_eq!(layout.areas().len(), 1);
}

#[test]
fn swapping_trades_places_and_keeps_identities() {
    let (mut layout, [editor, _, pcb]) = three();
    let before = rect_of(&layout, editor);
    layout.swap(editor, pcb);
    assert_eq!(rect_of(&layout, pcb), before);
    assert_eq!(layout.view(pcb), Some(View::Pcb));
}

#[test]
fn docking_moves_an_area_to_a_side_of_another() {
    let (mut layout, [editor, schematic, pcb]) = three();
    assert!(layout.dock(pcb, editor, Side::Top));
    let ids: Vec<_> = layout.areas().iter().map(|a| a.0).collect();
    assert_eq!(ids, vec![pcb, editor, schematic]);
    assert!(rect_of(&layout, pcb).bottom() < rect_of(&layout, editor).top());
    assert_eq!(rect_of(&layout, schematic).height(), 800.0);
}

#[test]
fn an_area_does_not_dock_to_itself() {
    let (mut layout, [editor, ..]) = three();
    let before = layout.clone();
    assert!(!layout.dock(editor, editor, Side::Left));
    assert_eq!(layout, before);
}

#[test]
fn dragging_a_border_moves_it_to_the_pointer() {
    let (mut layout, [editor, ..]) = three();
    let border = layout.place(screen()).borders[0].clone();
    layout.drag_border(&border, pos2(300.0, 10.0));
    assert!((rect_of(&layout, editor).right() - 300.0).abs() <= GAP);
}

#[test]
fn a_border_stops_before_it_crushes_an_area() {
    let (mut layout, [editor, ..]) = three();
    let border = layout.place(screen()).borders[0].clone();
    layout.drag_border(&border, pos2(-500.0, 0.0));
    assert!(rect_of(&layout, editor).width() >= MIN_SIDE - GAP);
}

#[test]
fn a_maximized_area_is_the_only_one_until_restored() {
    let (mut layout, [_, schematic, _]) = three();
    layout.toggle_maximized(schematic);
    let placed = layout.place(screen());
    assert_eq!(placed.areas.len(), 1);
    assert_eq!(placed.areas[0].2, screen());
    layout.toggle_maximized(schematic);
    assert_eq!(layout.place(screen()).areas.len(), 3);
}

#[test]
fn closing_the_maximized_area_brings_the_others_back() {
    let (mut layout, [_, schematic, _]) = three();
    layout.toggle_maximized(schematic);
    layout.close(schematic);
    assert_eq!(layout.place(screen()).areas.len(), 2);
}

#[test]
fn only_direct_neighbours_join() {
    let (layout, [editor, schematic, pcb]) = three();
    assert!(layout.can_join(schematic, pcb));
    assert!(!layout.can_join(schematic, editor), "the editor borders both");
    assert!(!layout.can_join(pcb, pcb));
}

#[test]
fn a_layout_survives_a_round_trip_through_its_file() {
    let layout = Layout::factory(true);
    let back = Layout::from_toml(&layout.to_toml()).unwrap();
    assert_eq!(back.to_toml(), layout.to_toml());
    assert_eq!(back.workspaces.len(), layout.workspaces.len());
}

#[test]
fn every_loaded_area_has_its_own_id() {
    let layout = Layout::from_toml(&Layout::factory(true).to_toml()).unwrap();
    let ids: Vec<AreaId> = layout
        .workspaces
        .iter()
        .flat_map(|w| w.root.areas())
        .map(|a| a.0)
        .collect();
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn a_split_after_loading_gets_a_new_id() {
    let mut layout = Layout::from_toml(&Layout::factory(false).to_toml()).unwrap();
    let ids: Vec<_> = layout.workspaces.iter().flat_map(|w| w.root.areas()).map(|a| a.0).collect();
    let new = layout.split(layout.areas()[0].0, Axis::Rows, 0.5).unwrap();
    assert!(!ids.contains(&new));
}

#[test]
fn a_damaged_file_is_an_error_or_repaired() {
    assert!(Layout::from_toml("active = 0\nworkspaces = []\n").is_err());
    assert!(Layout::from_toml("nonsense").is_err());
    let text = Layout::factory(false).to_toml().replace("active = 0", "active = 99");
    let layout = Layout::from_toml(&text).unwrap();
    assert!(layout.active < layout.workspaces.len());
    let mut wild = Layout::single(View::Editor);
    wild.split(wild.areas()[0].0, Axis::Rows, 0.5);
    let text = wild.to_toml().replace("ratio = 0.5", "ratio = 1e9");
    let placed = Layout::from_toml(&text).unwrap().place(screen());
    assert!(placed.areas.iter().all(|a| a.2.is_positive()));
}

#[test]
fn a_workspace_is_added_as_a_copy_and_shown() {
    let mut layout = Layout::factory(false);
    let count = layout.workspaces.len();
    let shape = layout.areas().iter().map(|a| a.1).collect::<Vec<_>>();
    layout.duplicate_workspace(0);
    assert_eq!(layout.workspaces.len(), count + 1);
    assert_eq!(layout.active, 1);
    assert_eq!(layout.areas().iter().map(|a| a.1).collect::<Vec<_>>(), shape);
    assert_ne!(layout.workspaces[0].name, layout.workspaces[1].name);
}

#[test]
fn removing_workspaces_keeps_the_last_and_a_valid_choice() {
    let mut layout = Layout::factory(false);
    layout.active = layout.workspaces.len() - 1;
    while layout.workspaces.len() > 1 {
        assert!(layout.remove_workspace(layout.workspaces.len() - 1));
        assert!(layout.active < layout.workspaces.len());
    }
    assert!(!layout.remove_workspace(0));
}

#[test]
fn revealing_a_view_switches_to_a_workspace_that_has_it() {
    let mut layout = Layout::factory(false);
    layout.active = 0;
    layout.reveal(View::Tests);
    assert!(layout.areas().iter().any(|a| a.1 == View::Tests));
    // Shown already: nothing moves.
    let active = layout.active;
    layout.reveal(View::Tests);
    assert_eq!(layout.active, active);
}

#[test]
fn revealing_a_view_no_workspace_has_adds_it() {
    let mut layout = Layout::single(View::Editor);
    layout.reveal(View::Pcb);
    assert!(layout.areas().iter().any(|a| a.1 == View::Pcb));
}

#[test]
fn revealing_a_view_ends_a_maximized_one() {
    let (mut layout, [editor, ..]) = three();
    layout.toggle_maximized(editor);
    layout.reveal(View::Pcb);
    assert_eq!(layout.place(screen()).areas.len(), 3);
}

#[test]
fn the_factory_layout_shows_the_code_and_every_live_view() {
    let layout = Layout::factory(false);
    let first: Vec<_> = layout.areas().iter().map(|a| a.1).collect();
    for view in [View::Files, View::Editor, View::Schematic, View::Pcb, View::View3d] {
        assert!(first.contains(&view), "{view:?} in the first workspace");
    }
    assert!(Layout::factory(true)
        .workspaces
        .iter()
        .any(|w| w.root.areas().iter().any(|a| a.1 == View::Sheet)));
}

#[test]
fn the_project_layout_wins_over_the_users_and_that_over_the_factory() {
    let dir = std::env::temp_dir().join(format!("layout-{}", uuid::Uuid::new_v4()));
    let files = Files { project: dir.join("p/.elec/layout.toml"), user: dir.join("u/layout.toml") };
    let load = || Layout::load(&files, false).0.areas().len();
    assert_eq!(load(), Layout::factory(false).areas().len());

    Layout::single(View::Pcb).save(&files.user).unwrap();
    assert_eq!(load(), 1);
    let (project, _) = three();
    project.save(&files.project).unwrap();
    assert_eq!(load(), 3);

    // A bad file is reported and passed over.
    std::fs::write(&files.project, "nonsense").unwrap();
    let (layout, problem) = Layout::load(&files, false);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(layout.areas().len(), 1);
    assert!(problem.unwrap().contains("layout.toml"));
}

#[test]
fn an_older_layout_gets_the_workspaces_for_programs_once() {
    // As written before there were any.
    let old = Layout::factory(false).to_toml().replace("has_programs = false\n", "").replace("active = 0", "active = 4");
    let mut layout = Layout::from_toml(&old).unwrap();
    layout.show_programs(false);
    assert_eq!(layout.workspaces.len(), 5);
    layout.show_programs(true);
    let names: Vec<_> = layout.workspaces.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["Design", "Parts", "Board", "Simulate", "Firmware", "Live", "Assist"]);
    assert_eq!(layout.workspace().name, "Assist", "the one shown stays");
    let mut ids: Vec<_> = layout.workspaces.iter().flat_map(|w| w.root.areas()).map(|a| a.0.0).collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count);

    // One that is deleted stays so, also in the file.
    assert!(layout.remove_workspace(5));
    let mut back = Layout::from_toml(&layout.to_toml()).unwrap();
    back.show_programs(true);
    assert_eq!(back.workspaces.len(), 6);
    assert!(!back.go_live());

    // Hidden ones are neither shown nor gone to.
    back.active = 4;
    back.show_programs(false);
    assert_eq!((back.active, back.shown().len()), (0, 5));
    back.reveal(View::Live);
    assert_eq!(back.active, 0);
}
