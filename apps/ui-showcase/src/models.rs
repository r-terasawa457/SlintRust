//! Zero-copy virtualized `slint::Model` adapters backed by `ui-kit` state structs.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelTracker, SharedString};
use ui_kit::pro_models::LogBufferState;
use ui_kit::table_model::DataGridState;
use ui_kit::tree_model::TreeModelState;

use crate::{DataGridRowItem, LogLineItem, TreeRowItem};

pub struct LiveTreeModel {
    state: Rc<RefCell<TreeModelState>>,
    notify: ModelNotify,
}

impl LiveTreeModel {
    pub fn new(state: Rc<RefCell<TreeModelState>>) -> Self {
        Self {
            state,
            notify: ModelNotify::default(),
        }
    }

    pub fn notify_reset(&self) {
        self.notify.reset();
    }

    pub fn notify_row_changed(&self, row: usize) {
        self.notify.row_changed(row);
    }
}

impl Model for LiveTreeModel {
    type Data = TreeRowItem;

    fn row_count(&self) -> usize {
        self.state.borrow().visible_rows().len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let st = self.state.borrow();
        let item = st.visible_rows().get(row)?;
        Some(TreeRowItem {
            id: item.id as i32,
            depth: item.depth as i32,
            label: SharedString::from(item.label.as_str()),
            meta: SharedString::from(item.meta.as_str()),
            has_children: item.has_children,
            expanded: item.expanded,
            selected: st.selected_id() == Some(item.id),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

pub struct LiveDataGridModel {
    state: Rc<RefCell<DataGridState>>,
    notify: ModelNotify,
}

impl LiveDataGridModel {
    pub fn new(state: Rc<RefCell<DataGridState>>) -> Self {
        Self {
            state,
            notify: ModelNotify::default(),
        }
    }

    pub fn notify_reset(&self) {
        self.notify.reset();
    }

    pub fn notify_row_changed(&self, row: usize) {
        self.notify.row_changed(row);
    }
}

impl Model for LiveDataGridModel {
    type Data = DataGridRowItem;

    fn row_count(&self) -> usize {
        self.state.borrow().visible_len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let st = self.state.borrow();
        let rec = st.get_visible(row)?;
        Some(DataGridRowItem {
            id: rec.id as i32,
            name: SharedString::from(rec.name.as_str()),
            category: SharedString::from(rec.category.as_str()),
            status: SharedString::from(rec.status.as_str()),
            priority: SharedString::from(rec.priority.as_str()),
            latency_text: SharedString::from(format!("{} ms", rec.latency_ms)),
            owner: SharedString::from(rec.owner.as_str()),
            selected: st.is_selected(rec.id),
            dirty: rec.dirty,
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

pub struct LiveLogModel {
    state: Rc<RefCell<LogBufferState>>,
    notify: ModelNotify,
}

impl LiveLogModel {
    pub fn new(state: Rc<RefCell<LogBufferState>>) -> Self {
        Self {
            state,
            notify: ModelNotify::default(),
        }
    }

    pub fn notify_reset(&self) {
        self.notify.reset();
    }
}

impl Model for LiveLogModel {
    type Data = LogLineItem;

    fn row_count(&self) -> usize {
        self.state.borrow().visible_len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let st = self.state.borrow();
        let line = st.get_visible(row)?;
        Some(LogLineItem {
            seq: line.seq as i32,
            timestamp: SharedString::from(line.timestamp.as_str()),
            level: SharedString::from(line.level.as_str()),
            module: SharedString::from(line.module.as_str()),
            message: SharedString::from(line.message.as_str()),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}
