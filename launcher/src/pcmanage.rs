/*
    written by: @corescripts
*/

//! Manage PC Games: the list of every Steam / Epic / added game (hide, edit, add), the edit
//! screen with its text fields, and the SteamGridDB icon picker. A child module of `shell`, so it
//! can reach the shell's private state.

use super::*;
use crate::pcgames::{self, EditModel, SgdbGame, SgdbIcon};

// >> screen state

pub(super) struct EditState {
    pub t0: f32,
    pub m: EditModel,
    /// 0 while the game is new
    pub universe: u64,
    pub editing: Option<usize>,
    pub note: String,
    pub confirm_remove: bool,
}

pub(super) struct PickerState {
    pub t0: f32,
    pub term: String,
    pub games: Vec<SgdbGame>,
    pub gi: usize,
    pub icons: Vec<SgdbIcon>,
    pub page: u32,
    pub loading: bool,
    pub exhausted: bool,
    pub scroll: f32,
    /// a chosen picture is downloading
    pub busy: bool,
}

const FIELD_NAMES: [&str; 4] = ["Title", "Creator", "Description", "Game executable"];

/// The end of `s` that fits `width`, so the caret stays visible while typing.
fn tail_fit(ui: &Ui, s: &str, font: Font, size: f32, width: f32) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut start = 0;
    while start < chars.len() && ui.measure(&chars[start..].iter().collect::<String>(), font, size) > width {
        start += 1;
    }
    chars[start..].iter().collect()
}

impl Shell {
    // >> list

    pub(super) fn open_manage_pc(&mut self, ui: &mut Ui, audio: &mut Audio) {
        audio.play("ScreenChange", 1.0);
        let t0 = ui.time;
        self.push(ui, Screen::ManagePc { t0, scroll: 0.0 });
    }

    pub(super) fn manage_pc(&mut self, ui: &mut Ui, input: &Input, audio: &mut Audio, blocked: bool) {
        let Some(Screen::ManagePc { t0, scroll }) = self.stack.last() else { return };
        let (t0, mut scroll) = (*t0, *scroll);
        let sa = SAFE;
        let old = self.fade(ui, t0);
        back_and_title(ui, "Manage PC Games");
        let rows = pcgames::manage_rows();
        self.want_icons(rows.iter().map(|r| r.universe).take(80).collect::<Vec<_>>());

        let mut add = false;
        let mut rescan = false;
        if button(ui, id("mpc", 0), Rect::new(sa.x + 16.0, sa.y + 200.0, 300.0, 72.0), "ADD GAME", true) {
            add = true;
        }
        if button(ui, id("mpc", 1), Rect::new(sa.x + 336.0, sa.y + 200.0, 300.0, 72.0), "RESCAN", false) {
            rescan = true;
        }
        let count = format!("{} games, {} hidden", rows.len(), rows.iter().filter(|r| r.hidden).count());
        ui.label(&count, Font::Light, SMALL_TITLE, Rect::new(sa.x + 660.0, sa.y + 200.0, 600.0, 72.0), Align::Start, Align::Center, LIGHT_GREY_TEXT, 1.0);

        let list = Rect::new(sa.x + 16.0, sa.y + 300.0, sa.w - 32.0, sa.h - 300.0 - 100.0);
        let row_h = 96.0;
        if rows.is_empty() {
            ui.label("No PC games found yet. Press ADD GAME to add one by hand.", Font::Light, TITLE, Rect::new(list.x, list.y + 40.0, list.w, 60.0), Align::Start, Align::Center, WHITE, 1.0);
        }
        let focused = rows.iter().position(|r| ui.is_focused(id("mpcrow", r.universe)));
        if let Some(i) = focused {
            let top = i as f32 * row_h;
            if top < scroll {
                scroll = top;
            } else if top + row_h > scroll + list.h {
                scroll = top + row_h - list.h;
            }
        }
        let mut edit = None;
        let mut toggle = None;
        ui.push_clip(Rect::new(list.x - 12.0, list.y - 4.0, list.w + 24.0, list.h + 8.0));
        for (i, r) in rows.iter().enumerate() {
            let rect = Rect::new(list.x, list.y + i as f32 * row_h - scroll, list.w, row_h - 8.0);
            if rect.y + rect.h < list.y - row_h || rect.y > list.y + list.h + row_h {
                continue;
            }
            let sel = id("mpcrow", r.universe);
            let f = ui.selectable(sel, rect);
            ui.rect(rect, if f { ED_BLUE } else { GREY_BUTTON }, if f { 1.0 } else { 0.85 });
            let ic = Rect::new(rect.x + 8.0, rect.y + 8.0, rect.h - 16.0, rect.h - 16.0);
            ui.rect(ic, CHARACTER_BG, 1.0);
            if let Some(u) = self.icons.get(&r.universe).cloned() {
                if u.contains("header.jpg") {
                    ui.image_cover(&u, ic, 1.0);
                } else {
                    ui.image(&u, ic, WHITE, 1.0);
                }
            }
            let dim = if r.hidden { 0.5 } else { 1.0 };
            let name = ui.fit(&r.name, Font::Regular, 34.0, rect.w - ic.w - 520.0);
            ui.label(&name, Font::Regular, 34.0, Rect::new(ic.x + ic.w + 20.0, rect.y, rect.w - ic.w - 520.0, rect.h), Align::Start, Align::Center, WHITE, dim);
            ui.label(&r.source, Font::Light, SMALL_TITLE, Rect::new(rect.x + rect.w - 480.0, rect.y, 300.0, rect.h), Align::End, Align::Center, LIGHT_GREY_TEXT, dim);
            if r.hidden {
                ui.label("HIDDEN", Font::Bold, SMALL_TITLE, Rect::new(rect.x + rect.w - 170.0, rect.y, 150.0, rect.h), Align::End, Align::Center, [0.95, 0.65, 0.2], 1.0);
            }
            if f {
                ui.selection_box(rect, 4.0);
            }
            if !blocked && ui.pressed(sel) {
                edit = Some(r.universe);
            }
            if f && !blocked && input.has(Btn::X) {
                toggle = Some((r.universe, !r.hidden));
            }
        }
        ui.pop_clip();

        let hide_label = focused.and_then(|i| rows.get(i)).map(|r| if r.hidden { "SHOW" } else { "HIDE" }).unwrap_or("HIDE");
        hint(ui, &glyph('X'), hide_label);
        let xw = 83.0 + 8.0 + ui.measure(&s::word(hide_label), Font::Regular, TITLE);
        hint_at(ui, &glyph('Y'), "ADD GAME", SAFE.x + SAFE.w - xw - 60.0);
        self.end_fade(ui, old);
        if let Some(Screen::ManagePc { scroll: sc, .. }) = self.stack.last_mut() {
            *sc = scroll;
        }
        if blocked {
            return;
        }
        if let Some((u, hidden)) = toggle {
            audio.play("ButtonPress", 1.0);
            pcgames::set_hidden(u, hidden);
            self.pc_refresh_lists();
        } else if let Some(u) = edit {
            audio.play("ButtonPress", 1.0);
            self.open_edit_pc(ui, Some(u));
        } else if add || input.has(Btn::Y) {
            audio.play("ButtonPress", 1.0);
            self.open_edit_pc(ui, None);
        } else if rescan {
            audio.play("ButtonPress", 1.0);
            pcgames::rescan();
            self.pc_refresh_lists();
        } else if input.has(Btn::B) {
            audio.play("ButtonPress", 1.0);
            self.pop(ui);
        }
    }

    // >> edit

    fn open_edit_pc(&mut self, ui: &mut Ui, universe: Option<u64>) {
        let m = universe.and_then(pcgames::edit_model).unwrap_or_default();
        let t0 = ui.time;
        self.push(ui, Screen::EditPc(Box::new(EditState { t0, m, universe: universe.unwrap_or(0), editing: None, note: String::new(), confirm_remove: false })));
    }

    pub(super) fn edit_pc(&mut self, ui: &mut Ui, input: &Input, audio: &mut Audio, blocked: bool) {
        let Some(Screen::EditPc(st)) = self.stack.last_mut() else { return };
        // text typed into the focused field
        if !blocked {
            if let Some(k) = st.editing {
                let field = match k {
                    0 => &mut st.m.name,
                    1 => &mut st.m.creator,
                    2 => &mut st.m.description,
                    _ => &mut st.m.launch,
                };
                if input.paste {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(t) = cb.get_text() {
                            field.push_str(t.lines().next().unwrap_or("").trim());
                        }
                    }
                }
                field.push_str(&input.typed);
                if input.backspace {
                    field.pop();
                }
                if input.enter || input.has(Btn::B) {
                    st.editing = None;
                }
            }
        }
        let (t0, m, universe, editing, note, confirm_remove) = (st.t0, st.m.clone(), st.universe, st.editing, st.note.clone(), st.confirm_remove);
        let sa = SAFE;
        let old = self.fade(ui, t0);
        back_and_title(ui, if universe == 0 { "Add PC Game" } else { "Edit PC Game" });
        let custom = m.is_custom();

        let mut begin_edit = None;
        let fields = [&m.name, &m.creator, &m.description, &m.launch];
        let count = if custom { 4 } else { 3 };
        for k in 0..count {
            let y = sa.y + 190.0 + k as f32 * 118.0;
            ui.label(FIELD_NAMES[k], Font::Regular, SMALL_TITLE, Rect::new(sa.x + 16.0, y, 600.0, 30.0), Align::Start, Align::Center, WHITE, 1.0);
            let w = if k == 3 { 800.0 } else { 950.0 };
            let r = Rect::new(sa.x + 16.0, y + 34.0, w, 64.0);
            let sel = id("epc", k as u64);
            let f = ui.selectable(sel, r);
            let active = editing == Some(k);
            ui.rect(r, if active { [0.16, 0.2, 0.26] } else { WHITE }, if active { 1.0 } else if f { TEXTBOX_SELECTED_ALPHA } else { TEXTBOX_DEFAULT_ALPHA });
            let text = fields[k];
            let shown = if active { tail_fit(ui, text, Font::Light, TITLE - 6.0, w - 40.0) } else { ui.fit(text, Font::Light, TITLE - 6.0, w - 40.0) };
            let caret = if active && (ui.time * 2.0) as i32 % 2 == 0 { "|" } else { "" };
            if shown.is_empty() && !active {
                ui.label(if k == 3 { "Pick the .exe with Browse" } else { "Not set" }, Font::Light, TITLE - 6.0, r.inset(16.0), Align::Start, Align::Center, GREY_TEXT, 1.0);
            } else {
                ui.label(&format!("{shown}{caret}"), Font::Light, TITLE - 6.0, r.inset(16.0), Align::Start, Align::Center, WHITE, 1.0);
            }
            if f {
                ui.selection_box(r, 4.0);
            }
            if !blocked && ui.pressed(sel) {
                begin_edit = Some(k);
            }
        }
        let mut browse = false;
        if custom && button(ui, id("epc", 13), Rect::new(sa.x + 16.0 + 820.0, sa.y + 190.0 + 3.0 * 118.0 + 34.0, 190.0, 64.0), "BROWSE", false) {
            browse = true;
        }

        // icon preview and its three buttons
        let px = sa.x + 1180.0;
        ui.label("Icon", Font::Regular, SMALL_TITLE, Rect::new(px, sa.y + 190.0, 400.0, 30.0), Align::Start, Align::Center, WHITE, 1.0);
        let prev = Rect::new(px, sa.y + 224.0, 280.0, 280.0);
        ui.rect(prev, CHARACTER_BG, 1.0);
        let shown_icon = if m.icon.is_empty() { self.icons.get(&universe).cloned() } else { Some(m.icon.clone()) };
        let loaded = shown_icon.as_ref().map(|u| if u.contains("header.jpg") { ui.image_cover(u, prev, 1.0) } else { ui.image(u, prev, WHITE, 1.0) }).unwrap_or(false);
        if !loaded {
            ui.image("rbxasset://textures/ui/Shell/Icons/NoGameImageIcon.png", Rect::new(prev.x + 89.0, prev.y + 89.0, 102.0, 102.0), WHITE, 1.0);
        }
        let (mut pick_online, mut upload, mut reset) = (false, false, false);
        pick_online |= button(ui, id("epc", 10), Rect::new(px, prev.y + 296.0, 280.0, 60.0), "FIND ONLINE", false);
        upload |= button(ui, id("epc", 11), Rect::new(px, prev.y + 368.0, 280.0, 60.0), "UPLOAD", false);
        reset |= button(ui, id("epc", 12), Rect::new(px, prev.y + 440.0, 280.0, 60.0), "AUTO ICON", false);

        // bottom row
        let by = sa.y + sa.h - 190.0;
        let mut save = false;
        let mut hide = false;
        let mut remove = false;
        let mut cancel = false;
        save |= button(ui, id("epc", 20), Rect::new(sa.x + 16.0, by, 260.0, 72.0), "SAVE", true);
        hide |= button(ui, id("epc", 21), Rect::new(sa.x + 296.0, by, 300.0, 72.0), if m.hidden { "SHOW GAME" } else { "HIDE GAME" }, false);
        if custom && universe != 0 {
            remove |= button(ui, id("epc", 22), Rect::new(sa.x + 616.0, by, 360.0, 72.0), if confirm_remove { "PRESS AGAIN" } else { "REMOVE GAME" }, false);
        }
        cancel |= button(ui, id("epc", 23), Rect::new(sa.x + 996.0, by, 260.0, 72.0), "CANCEL", false);
        if !note.is_empty() {
            let n = ui.fit(&note, Font::Light, SMALL_TITLE, sa.w - 40.0);
            ui.label(&n, Font::Light, SMALL_TITLE, Rect::new(sa.x + 16.0, by + 84.0, sa.w - 40.0, 40.0), Align::Start, Align::Center, [0.95, 0.65, 0.2], 1.0);
        } else if !custom {
            ui.label("Steam and Epic games can be renamed, re-described and given another icon. Their launch path is managed by the launcher.", Font::Light, 20.0, Rect::new(sa.x + 16.0, by + 84.0, sa.w - 40.0, 40.0), Align::Start, Align::Center, GREY_TEXT, 1.0);
        }
        self.end_fade(ui, old);

        // leaving a field by moving off it ends the edit
        if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
            if let Some(k) = st.editing {
                if !ui.is_focused(id("epc", k as u64)) {
                    st.editing = None;
                }
            }
            if let Some(k) = begin_edit {
                st.editing = Some(k);
            }
        }
        if blocked {
            return;
        }
        let tx = self.tx.clone();
        if browse {
            audio.play("ButtonPress", 1.0);
            spawn(&tx, move || match pcgames::pick_file("Choose the game", "Programs|*.exe;*.bat;*.cmd|All files|*.*") {
                Some(p) => Msg::PcExe(p),
                None => Msg::PcExe(String::new()),
            });
        } else if upload {
            audio.play("ButtonPress", 1.0);
            spawn(&tx, move || match pcgames::pick_file("Choose an icon", "Pictures|*.png;*.jpg;*.jpeg;*.bmp") {
                Some(p) => Msg::PcIcon(pcgames::import_image(&p).map_err(|e| e.to_string())),
                None => Msg::PcIcon(Err(String::new())),
            });
        } else if pick_online {
            audio.play("ButtonPress", 1.0);
            if m.name.trim().is_empty() {
                self.set_edit_note("Type a title first, then look for its icon.");
            } else {
                self.open_icon_picker(ui, m.name.trim().to_string());
            }
        } else if reset {
            audio.play("ButtonPress", 1.0);
            if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
                st.m.icon.clear();
            }
            if universe != 0 {
                pcgames::reset_icon(universe);
                self.pc_refresh_game(universe);
            }
            self.set_edit_note("Back to the automatic icon.");
        } else if save {
            audio.play("ButtonPress", 1.0);
            if custom && m.launch.trim().is_empty() {
                self.set_edit_note("Pick the game's .exe with Browse before saving.");
            } else {
                match pcgames::save_model(&m) {
                    Ok(u) => {
                        self.pc_refresh_game(u);
                        self.pc_refresh_lists();
                        self.pop(ui);
                    }
                    Err(e) => self.set_edit_note(&e.to_string()),
                }
            }
        } else if hide {
            audio.play("ButtonPress", 1.0);
            if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
                st.m.hidden = !st.m.hidden;
            }
        } else if remove {
            audio.play("ButtonPress", 1.0);
            if confirm_remove {
                pcgames::remove_custom(universe);
                self.pc_refresh_lists();
                self.pop(ui);
            } else if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
                st.confirm_remove = true;
            }
        } else if cancel || (input.has(Btn::B) && editing.is_none()) {
            audio.play("ButtonPress", 1.0);
            self.pop(ui);
        }
    }

    fn set_edit_note(&mut self, text: &str) {
        if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
            st.note = text.to_string();
        }
    }

    // >> icon picker

    fn open_icon_picker(&mut self, ui: &mut Ui, term: String) {
        let t0 = ui.time;
        let t = term.clone();
        spawn(&self.tx, move || Msg::SgdbGames(t.clone(), pcgames::sgdb_games(&t)));
        self.push(ui, Screen::IconPicker(Box::new(PickerState { t0, term, games: Vec::new(), gi: 0, icons: Vec::new(), page: 0, loading: true, exhausted: false, scroll: 0.0, busy: false })));
    }

    fn fetch_icons(&mut self, game: u64, page: u32) {
        spawn(&self.tx, move || Msg::SgdbIcons(game, page, pcgames::sgdb_icons(game, page, 48)));
    }

    pub(super) fn icon_picker(&mut self, ui: &mut Ui, input: &Input, audio: &mut Audio, blocked: bool) {
        let Some(Screen::IconPicker(st)) = self.stack.last() else { return };
        let (t0, term, games, gi, icons, page, loading, exhausted, mut scroll, busy) = (st.t0, st.term.clone(), st.games.clone(), st.gi, st.icons.clone(), st.page, st.loading, st.exhausted, st.scroll, st.busy);
        let sa = SAFE;
        let old = self.fade(ui, t0);
        back_and_title(ui, "Choose an icon");
        let game_name = games.get(gi).map(|g| g.name.clone()).unwrap_or_else(|| term.clone());
        let header = if games.len() > 1 { format!("{game_name}  ({} of {} matches)", gi + 1, games.len()) } else { game_name };
        ui.label(&ui.fit(&header, Font::Regular, 30.0, 1100.0), Font::Regular, 30.0, Rect::new(sa.x + 16.0, sa.y + 190.0, 1100.0, 40.0), Align::Start, Align::Center, WHITE, 1.0);

        let (cols, tile, gap) = (7usize, 190.0, 22.0);
        let gx = sa.x + 16.0;
        let gy = sa.y + 250.0;
        let view_h = sa.h - 250.0 - 110.0;
        let focused = icons.iter().enumerate().position(|(k, _)| ui.is_focused(id("sgdb", k as u64)));
        if let Some(k) = focused {
            let row_top = (k / cols) as f32 * (tile + gap);
            if row_top < scroll {
                scroll = row_top;
            } else if row_top + tile > scroll + view_h {
                scroll = row_top + tile - view_h;
            }
        }
        let mut chosen = None;
        ui.push_clip(Rect::new(gx - 14.0, gy - 6.0, sa.w, view_h + 12.0));
        for (k, ic) in icons.iter().enumerate() {
            let r = Rect::new(gx + (k % cols) as f32 * (tile + gap), gy + (k / cols) as f32 * (tile + gap) - scroll, tile, tile);
            if r.y + r.h < gy - tile || r.y > gy + view_h + tile {
                continue;
            }
            let sel = id("sgdb", k as u64);
            let f = ui.selectable(sel, r);
            ui.rect(r, CHARACTER_BG, 1.0);
            ui.image(&ic.thumb, r, WHITE, 1.0);
            if ic.official {
                ui.rect(Rect::new(r.x, r.y, 12.0, 12.0), BLUE_BUTTON, 1.0);
            }
            if f {
                ui.selection_box(r, 7.0);
            }
            if !blocked && ui.pressed(sel) {
                chosen = Some(ic.best.clone());
            }
        }
        ui.pop_clip();
        if icons.is_empty() {
            if loading {
                self.loading(ui, Vec2::new(960.0, 600.0));
            } else {
                ui.label("No icons found for that title. Go back and edit the title.", Font::Light, TITLE, Rect::new(gx, gy + 40.0, sa.w, 60.0), Align::Start, Align::Center, WHITE, 1.0);
            }
        }
        if let Some(ic) = focused.and_then(|k| icons.get(k)) {
            let line = format!("{} by {}   {} likes", if ic.official { "Official" } else { "Community" }, if ic.author.is_empty() { "unknown" } else { &ic.author }, ic.hearts);
            ui.label(&line, Font::Light, SMALL_TITLE, Rect::new(sa.x + 16.0, sa.y + sa.h - 96.0, 1100.0, 40.0), Align::Start, Align::Center, LIGHT_GREY_TEXT, 1.0);
        }
        if busy {
            ui.rect(Rect::new(-4000.0, -4000.0, 10000.0, 10000.0), [0.0; 3], 0.6);
            self.loading(ui, Vec2::new(960.0, 540.0));
        }
        if games.len() > 1 {
            hint_left(ui, &glyph('L'), "LB / RB: OTHER MATCH");
        }
        self.end_fade(ui, old);

        // more pages as the focus nears the end
        let mut want_more = false;
        if let Some(k) = focused {
            if k + 2 * cols >= icons.len() && !loading && !exhausted && !games.is_empty() {
                want_more = true;
            }
        }
        let mut switch = None;
        if !blocked && games.len() > 1 && !busy {
            if input.has(Btn::RB) {
                switch = Some((gi + 1) % games.len());
            } else if input.has(Btn::LB) {
                switch = Some((gi + games.len() - 1) % games.len());
            }
        }
        if let Some(Screen::IconPicker(st)) = self.stack.last_mut() {
            st.scroll = scroll;
            if want_more {
                st.page = page + 1;
                st.loading = true;
            }
            if let Some(n) = switch {
                st.gi = n;
                st.icons.clear();
                st.page = 0;
                st.loading = true;
                st.exhausted = false;
                st.scroll = 0.0;
            }
        }
        if want_more {
            if let Some(g) = games.get(gi) {
                self.fetch_icons(g.id, page + 1);
            }
        }
        if let Some(n) = switch {
            audio.play("MoveSelection", 1.0);
            if let Some(g) = games.get(n) {
                self.fetch_icons(g.id, 0);
            }
        }
        if blocked {
            return;
        }
        if let Some(url) = chosen {
            audio.play("ButtonPress", 1.0);
            if let Some(Screen::IconPicker(st)) = self.stack.last_mut() {
                st.busy = true;
            }
            spawn(&self.tx, move || Msg::PcIcon(pcgames::cache_icon(&url).map_err(|e| e.to_string())));
        } else if input.has(Btn::B) && !busy {
            audio.play("ButtonPress", 1.0);
            self.pop(ui);
        }
    }

    // >> messages

    pub(super) fn on_sgdb_games(&mut self, term: String, games: Vec<SgdbGame>) {
        let mut first = None;
        if let Some(Screen::IconPicker(st)) = self.stack.last_mut() {
            if st.term == term {
                first = games.first().map(|g| g.id);
                st.loading = first.is_some();
                st.exhausted = first.is_none();
                st.games = games;
            }
        }
        if let Some(g) = first {
            self.fetch_icons(g, 0);
        }
    }

    pub(super) fn on_sgdb_icons(&mut self, game: u64, page: u32, icons: Vec<SgdbIcon>) {
        let ids: Vec<String> = icons.iter().map(|i| i.thumb.clone()).collect();
        if let Some(Screen::IconPicker(st)) = self.stack.last_mut() {
            if st.games.get(st.gi).map(|g| g.id) == Some(game) && st.page == page {
                st.loading = false;
                st.exhausted = icons.is_empty();
                for ic in icons {
                    if !st.icons.iter().any(|o| o.thumb == ic.thumb) {
                        st.icons.push(ic);
                    }
                }
            }
        }
        let _ = ids;
    }

    /// A picture was chosen (online or uploaded): it goes into the edit screen under the picker.
    pub(super) fn on_pc_icon(&mut self, ui: &mut Ui, r: Result<String, String>) {
        if matches!(self.stack.last(), Some(Screen::IconPicker(_))) {
            if let Some(Screen::IconPicker(st)) = self.stack.last_mut() {
                st.busy = false;
            }
            if r.is_ok() {
                self.pop(ui);
            }
        }
        if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
            match r {
                Ok(url) => {
                    st.m.icon = url;
                    st.note = "Icon changed. Press SAVE to keep it.".into();
                }
                Err(e) if !e.is_empty() => st.note = e,
                Err(_) => {}
            }
        }
    }

    pub(super) fn on_pc_exe(&mut self, path: String) {
        if path.is_empty() {
            return;
        }
        if let Some(Screen::EditPc(st)) = self.stack.last_mut() {
            if st.m.name.trim().is_empty() {
                st.m.name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            }
            st.m.launch = path;
        }
    }

    // >> keeping the lists in step

    /// A game's picture or text changed: forget what was loaded so it loads again.
    pub(super) fn pc_refresh_game(&mut self, universe: u64) {
        self.icons.remove(&universe);
        self.icons_requested.remove(&universe);
        self.details.remove(&universe);
        self.details_requested.remove(&universe);
        self.want_icons([universe]);
    }

    /// Rebuild the PC rows (Games tab, favorites, recents) after hiding, adding or rescanning.
    pub(super) fn pc_refresh_lists(&mut self) {
        if !pcgames::enabled() {
            return;
        }
        let all = pcgames::all();
        self.want_icons(all.iter().map(|g| g.universe_id).collect::<Vec<_>>());
        let fav = pcgames::favorites();
        if pcgames::only() {
            // Games tab: everything, then one row per store
            let mut sorts = vec![Sort { id: "pc-all".into(), title: "All Games".into(), games: all.clone() }];
            for source in ["Steam", "Epic Games", "Custom"] {
                let in_source: Vec<GameInfo> = all.iter().filter(|g| pcgames::source_of(g.universe_id).as_deref() == Some(source)).cloned().collect();
                if !in_source.is_empty() {
                    sorts.push(Sort { id: format!("pc-{source}"), title: if source == "Custom" { "Added Games".into() } else { format!("{source}") }, games: in_source });
                }
            }
            self.sorts = Some(sorts);
            self.favorites = Some(fav);
            self.recent = Some(pcgames::recent());
        } else {
            if let Some(sorts) = self.sorts.as_mut() {
                sorts.retain(|s| s.id != "pc-games");
                if !all.is_empty() {
                    sorts.push(Sort { id: "pc-games".into(), title: "PC Games".into(), games: all });
                }
            }
            // PC favorites lead, Roblox ones follow
            let roblox: Vec<GameInfo> = self.favorites.clone().unwrap_or_default().into_iter().filter(|g| !pcgames::is_pc(g.universe_id)).collect();
            self.favorites = Some(fav.into_iter().chain(roblox).collect());
        }
    }

    // >> standalone mode

    /// PC Games = On: no Roblox account, the Steam account stands in for the profile.
    pub(super) fn enter_pc_only(&mut self, ui: &mut Ui) {
        let name = pcgames::steam_account().map(|a| a.1).filter(|n| !n.is_empty()).unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_else(|_| "Player".into()));
        let user = User { id: 1, name: name.clone(), display_name: name };
        self.ach.sign_in(user.id);
        self.user = Some(user);
        self.session = None;
        self.friends = Some(Vec::new());
        self.avatar = Some(String::new());
        self.avatar_full = None;
        self.robux = None;
        self.stack = vec![Screen::Hub];
        self.focus_memory.clear();
        self.tab = 0;
        self.tab_t0 = ui.time;
        ui.focus = Some(id("tab", 0));
        self.pc_only_active = true;
        self.pc_refresh_lists();
        spawn(&self.tx, || match pcgames::steam_profile() {
            Some((n, a)) => Msg::PcProfile(n, a),
            None => Msg::PcProfile(String::new(), String::new()),
        });
    }

    /// Leaving standalone mode: back to the "Press A to Begin" screen to sign in.
    pub(super) fn leave_pc_only(&mut self, ui: &mut Ui) {
        self.pc_only_active = false;
        self.user = None;
        self.avatar = None;
        self.friends = None;
        self.sorts = None;
        self.favorites = None;
        self.recent = None;
        self.focus_memory.clear();
        ui.focus = None;
        self.stack = vec![Screen::Engagement { leaving: None, authing: false }];
    }
}

// >> end << //
