//! A modal editor inside F2. Its selection is transient until one of the two
//! save actions succeeds. Gameplay remains behind the existing draft gate.
mod view;
pub use view::{display, highlight, scale};

use bevy::{ecs::system::SystemParam, prelude::*};
use billiards_game::Session;

use super::Action;
use crate::{
    restart::{RestartFailed, RestartGame},
    settings::Settings,
    tables::TableCatalog,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    Select(usize),
    Previous,
    Next,
    Back,
    Save,
    Confirm,
}

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    Save,
    Restart,
}

#[derive(Resource, Default)]
pub struct Picker {
    selected: Option<usize>,
    error: Option<Failure>,
    saved_notice: Option<(f64, [String; 2])>,
}

impl Picker {
    pub fn open(&self) -> bool {
        self.selected.is_some()
    }

    pub fn saved_table(&self, elapsed: f64, chinese: bool) -> Option<&str> {
        let (until, names) = self.saved_notice.as_ref()?;
        (elapsed < *until).then(|| names[usize::from(!chinese)].as_str())
    }

    fn select(&mut self, index: usize) {
        self.saved_notice = None;
        self.selected = Some(index);
        self.error = None;
    }
}

#[derive(SystemParam)]
pub struct PickerInput<'w, 's> {
    picker: ResMut<'w, Picker>,
    catalog: Res<'w, TableCatalog>,
    clock: Res<'w, Time<Real>>,
    commands: Commands<'w, 's>,
}

impl PickerInput<'_, '_> {
    pub(super) fn handle(
        &mut self,
        settings: &mut Settings,
        session: &mut Session,
        keys: &ButtonInput<KeyCode>,
        clicked: Option<Action>,
    ) -> bool {
        let Some(set) = self.catalog.selectable(&session.setup().table.id) else {
            if self.picker.open() {
                *self.picker = Picker::default();
                return true;
            }
            return false;
        };
        let styles = set.styles();
        let Some(index) = self.picker.selected else {
            if clicked == Some(Action::OpenTables) || keys.just_pressed(KeyCode::KeyT) {
                let draft = settings.draft.as_mut().expect("F2 draft");
                draft.dragging = None;
                self.picker
                    .select(set.resolve(draft.table_style.as_deref()));
                return true;
            }
            return false;
        };

        let Some(selected) = styles.get(index) else {
            *self.picker = Picker::default();
            return true;
        };
        let action = match clicked {
            _ if keys.just_pressed(KeyCode::Escape) => Choice::Back,
            _ if keys.just_pressed(KeyCode::Enter) => Choice::Confirm,
            _ if keys.just_pressed(KeyCode::F2) => Choice::Save,
            _ if keys.just_pressed(KeyCode::ArrowLeft) => Choice::Previous,
            _ if keys.just_pressed(KeyCode::ArrowRight) => Choice::Next,
            _ if keys.just_pressed(KeyCode::Home) => Choice::Select(set.resolve(None)),
            Some(Action::Table(action)) => action,
            _ => return true,
        };
        match action {
            Choice::Back => *self.picker = Picker::default(),
            Choice::Previous => self
                .picker
                .select((index + styles.len() - 1) % styles.len()),
            Choice::Next => self.picker.select((index + 1) % styles.len()),
            Choice::Select(i) => {
                if i < styles.len() && i != index {
                    self.picker.select(i);
                }
            }
            Choice::Save | Choice::Confirm => {
                if settings.accept_table(session, &selected.id) {
                    *self.picker = Picker::default();
                    if selected.id != set.active().id {
                        if action == Choice::Confirm {
                            self.commands.trigger(RestartGame);
                        } else {
                            self.picker.saved_notice =
                                Some((self.clock.elapsed_secs_f64() + 3.5, selected.name.clone()));
                        }
                    }
                } else {
                    self.picker.error = Some(Failure::Save);
                }
            }
        }
        true
    }
}

pub fn restart_failed(
    _: On<RestartFailed>,
    mut settings: ResMut<Settings>,
    session: Res<Session>,
    catalog: Res<TableCatalog>,
    mut picker: ResMut<Picker>,
) {
    let id = &session.setup().table.id;
    if let Some(set) = catalog.selectable(id) {
        settings.open(&session);
        picker.select(set.resolve(settings.table_styles().get(id).map(String::as_str)));
        picker.error = Some(Failure::Restart);
    }
}
