//! Wall 7 Solution: Custom Lazy `slint::Model<Data = DynamicGridRow>`.
//!
//! Instead of eagerly allocating 100,000 `VecModel<DynamicCellData>` + 1,200,000 `SharedString`s
//! upfront, `LazyDynamicTableModel` materializes `DynamicGridRow` on-demand inside `row_data(row)`
//! ONLY for the ~20–30 rows currently visible in the `ListView` viewport!

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelRc, ModelTracker, VecModel};
use ui_kit::dynamic_table::DynamicTableState;

use crate::{DynamicCellData, DynamicGridRow};

pub struct LazyDynamicTableModel {
    table: Rc<RefCell<DynamicTableState>>,
    notify: ModelNotify,
}

impl LazyDynamicTableModel {
    pub fn new(table: Rc<RefCell<DynamicTableState>>) -> Self {
        Self {
            table,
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

impl Model for LazyDynamicTableModel {
    type Data = DynamicGridRow;

    fn row_count(&self) -> usize {
        self.table.borrow().visible_rows()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let table = self.table.borrow();
        let (raw_row, _rowid, cells) = table.get_visible_row(row)?;
        let cols = table.columns();
        let selected = table.selected_visible_row() == Some(row);

        let mut cell_views = Vec::with_capacity(cols.len());
        for (cidx, col) in cols.iter().enumerate() {
            let cell = cells.get(cidx);
            let val = cell
                .map(|c| c.display_text())
                .unwrap_or_else(|| "NULL".to_string());
            let edit_text = cell.map(|c| c.edit_text()).unwrap_or_default();
            let is_null = cell.is_none_or(|c| c.is_null());
            let is_blob = cell.is_some_and(|c| c.is_blob());
            cell_views.push(DynamicCellData {
                text: val.into(),
                edit_text: edit_text.into(),
                type_tag: col.type_tag.as_str().into(),
                is_null,
                is_blob,
                is_dirty: table.is_cell_dirty(raw_row, cidx),
                width: col.width_px,
                align_right: col.type_tag.is_numeric(),
            });
        }

        Some(DynamicGridRow {
            row_index: row as i32,
            row_number: (row + 1).to_string().into(),
            selected,
            cells: ModelRc::from(Rc::new(VecModel::from(cell_views))),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Helper used by `--bench` to quantitatively compare eager nested `VecModel` materialization
/// against `LazyDynamicTableModel` on 100,000 rows x 12 columns.
pub fn materialize_eager_vec_model(table: &DynamicTableState) -> Rc<VecModel<DynamicGridRow>> {
    let cols = table.columns();
    let total = table.visible_rows();
    let mut rows = Vec::with_capacity(total);
    for vrow in 0..total {
        if let Some((raw_row, _, cells)) = table.get_visible_row(vrow) {
            let mut cell_views = Vec::with_capacity(cols.len());
            for (cidx, col) in cols.iter().enumerate() {
                let cell = cells.get(cidx);
                let val = cell
                    .map(|c| c.display_text())
                    .unwrap_or_else(|| "NULL".to_string());
                let edit_text = cell.map(|c| c.edit_text()).unwrap_or_default();
                let is_null = cell.is_none_or(|c| c.is_null());
                let is_blob = cell.is_some_and(|c| c.is_blob());
                cell_views.push(DynamicCellData {
                    text: val.into(),
                    edit_text: edit_text.into(),
                    type_tag: col.type_tag.as_str().into(),
                    is_null,
                    is_blob,
                    is_dirty: table.is_cell_dirty(raw_row, cidx),
                    width: col.width_px,
                    align_right: col.type_tag.is_numeric(),
                });
            }
            rows.push(DynamicGridRow {
                row_index: vrow as i32,
                row_number: (vrow + 1).to_string().into(),
                selected: false,
                cells: ModelRc::from(Rc::new(VecModel::from(cell_views))),
            });
        }
    }
    Rc::new(VecModel::from(rows))
}
