//! Phase 4-2c controller module: Toast/Notification Center, DnD Reorder/Kanban + Undo, and Pro Tools (100k Log, Diff, Charts, PropertyGrid).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::{
    ComponentHandle, DataTransfer, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    Timer, TimerMode, VecModel,
};
use ui_kit::kanban_state::{KanbanCard, KanbanState, ReorderItem, ReorderableListState};
use ui_kit::pro_models::{DiffModelState, LogBufferState, LogLevel, PropertyGridState};
use ui_kit::toast_manager::{ToastEntry, ToastManager, ToastSeverity};
use ui_kit::undo_stack::UndoStack;

use crate::models::LiveLogModel;
use crate::{
    BarChartItem, KanbanCardItem, PropertyRowItem, ReorderRowItem, ShowcaseWindow, SplitDiffItem,
    ToastItemData, UnifiedDiffItem,
};

thread_local! {
    static ACTIVE_PRO_STATE: RefCell<Option<Weak<RefCell<ProState>>>> = const { RefCell::new(None) };
}

const SYNC_STATES: &[&str] = &["saved", "saving", "dirty", "offline"];

struct DeletedReorderItem {
    index: usize,
    item: ReorderItem,
}

struct ProState {
    toasts: ToastManager,
    toast_timer: Timer,
    sync_index: usize,
    last_deleted: Option<DeletedReorderItem>,

    reorder: ReorderableListState,
    kanban: KanbanState,
    kanban_undo: UndoStack<Vec<KanbanCard>>,

    logs: Rc<RefCell<LogBufferState>>,
    log_model: Rc<LiveLogModel>,
    props: PropertyGridState,

    active_toast_model: Rc<VecModel<ToastItemData>>,
    history_toast_model: Rc<VecModel<ToastItemData>>,
    reorder_model: Rc<VecModel<ReorderRowItem>>,
    backlog_model: Rc<VecModel<KanbanCardItem>>,
    progress_model: Rc<VecModel<KanbanCardItem>>,
    done_model: Rc<VecModel<KanbanCardItem>>,
    prop_model: Rc<VecModel<PropertyRowItem>>,
}

pub struct ProController {
    state: Rc<RefCell<ProState>>,
}

impl ProController {
    pub fn attach(ui: &ShowcaseWindow) -> Self {
        let mut toasts = ToastManager::new();
        toasts.push(
            ToastSeverity::Info,
            "Phase 4-2 全 7 セクション稼働中",
            "Toast・Notification Center・Kanban・100k ログが利用可能です。",
            "",
            "",
        );

        let logs = Rc::new(RefCell::new(LogBufferState::from_generated(100_000)));
        let log_model = Rc::new(LiveLogModel::new(logs.clone()));
        let diff = DiffModelState::from_sample();

        let unified_rows: Vec<UnifiedDiffItem> = diff
            .unified
            .iter()
            .map(|l| UnifiedDiffItem {
                old_line: l.old_line.clone().into(),
                new_line: l.new_line.clone().into(),
                kind: l.kind.as_str().into(),
                text: l.text.clone().into(),
            })
            .collect();
        let split_rows: Vec<SplitDiffItem> = diff
            .split
            .iter()
            .map(|r| SplitDiffItem {
                left_no: r.left_no.clone().into(),
                left_text: r.left_text.clone().into(),
                left_kind: r.left_kind.as_str().into(),
                right_no: r.right_no.clone().into(),
                right_text: r.right_text.clone().into(),
                right_kind: r.right_kind.as_str().into(),
            })
            .collect();

        ui.set_pro_unified_diff(ModelRc::new(VecModel::from(unified_rows)));
        ui.set_pro_split_diff(ModelRc::new(VecModel::from(split_rows)));
        ui.set_pro_diff_stats(SharedString::from(format!(
            "(+{} / -{})",
            diff.added_count, diff.removed_count
        )));

        let chart_bars = vec![
            BarChartItem { label: "Skia GL".into(), ratio: 0.96, value_text: "60 fps".into() },
            BarChartItem { label: "Skia WGPU".into(), ratio: 0.93, value_text: "58 fps".into() },
            BarChartItem { label: "FemtoVG".into(), ratio: 0.88, value_text: "55 fps".into() },
            BarChartItem { label: "Software".into(), ratio: 0.58, value_text: "36 fps".into() },
        ];
        ui.set_pro_chart_bars(ModelRc::new(VecModel::from(chart_bars)));

        let active_toast_model = Rc::new(VecModel::default());
        let history_toast_model = Rc::new(VecModel::default());
        let reorder_model = Rc::new(VecModel::default());
        let backlog_model = Rc::new(VecModel::default());
        let progress_model = Rc::new(VecModel::default());
        let done_model = Rc::new(VecModel::default());
        let prop_model = Rc::new(VecModel::default());

        ui.set_active_toasts(ModelRc::from(active_toast_model.clone()));
        ui.set_notification_history(ModelRc::from(history_toast_model.clone()));
        ui.set_reorder_items(ModelRc::from(reorder_model.clone()));
        ui.set_backlog_cards(ModelRc::from(backlog_model.clone()));
        ui.set_progress_cards(ModelRc::from(progress_model.clone()));
        ui.set_done_cards(ModelRc::from(done_model.clone()));
        ui.set_pro_log_lines(ModelRc::from(log_model.clone()));
        ui.set_pro_property_items(ModelRc::from(prop_model.clone()));

        let state = Rc::new(RefCell::new(ProState {
            toasts,
            toast_timer: Timer::default(),
            sync_index: 0,
            last_deleted: None,
            reorder: ReorderableListState::from_sample(),
            kanban: KanbanState::from_sample(),
            kanban_undo: UndoStack::new(32),
            logs,
            log_model,
            props: PropertyGridState::from_sample(),
            active_toast_model,
            history_toast_model,
            reorder_model,
            backlog_model,
            progress_model,
            done_model,
            prop_model,
        }));

        ACTIVE_PRO_STATE.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&state));
        });

        // Register callbacks BEFORE populating models so DragArea.data bindings never cache empty payloads.
        wire_pro_callbacks(ui, &state);

        {
            let st = state.borrow();
            sync_toasts(ui, &st);
            sync_dnd(ui, &st);
            sync_logs(ui, &st);
            sync_props(&st);
            ui.set_sync_state(SYNC_STATES[st.sync_index].into());
        }

        Self { state }
    }

    pub fn push_demo_undo_toast(&self, ui: &ShowcaseWindow) {
        let mut st = self.state.borrow_mut();
        st.toasts.push(
            ToastSeverity::Success,
            "項目をアーカイブしました",
            "Optimistic UI により即座に反映されました。",
            "元に戻す",
            "demo-undo",
        );
        sync_toasts(ui, &st);
    }

    pub fn clear_active_toasts(&self, ui: &ShowcaseWindow) {
        let mut st = self.state.borrow_mut();
        let ids: Vec<u64> = st.toasts.active_toasts().iter().map(|t| t.id).collect();
        for id in ids {
            st.toasts.dismiss_active(id);
        }
        sync_toasts(ui, &st);
    }

    pub fn open_notification_drawer(&self, ui: &ShowcaseWindow) {
        let mut st = self.state.borrow_mut();
        st.toasts.mark_all_read();
        sync_toasts(ui, &st);
        ui.set_notification_drawer_open(true);
    }
}

fn wire_pro_callbacks(ui: &ShowcaseWindow, state: &Rc<RefCell<ProState>>) {
    // Toasts & Notifications
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_trigger_toast(move |sev| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let (severity, title, msg) = match sev.as_str() {
                "error" => (
                    ToastSeverity::Error,
                    "同期エラー（再試行可能）",
                    "ネットワーク一時切断のためローカルキューへ退避しました。",
                ),
                "warning" => (
                    ToastSeverity::Warning,
                    "未保存の変更があります",
                    "設定変更を反映するには保存を実行してください。",
                ),
                _ => (
                    ToastSeverity::Success,
                    "変更を保存しました",
                    "原子的ファイル保存（Atomic Save）が完了しました。",
                ),
            };
            st.toasts.push(severity, title, msg, "", "");
            sync_toasts(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_trigger_optimistic_undo(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.toasts.push(
                ToastSeverity::Warning,
                "アイテムを削除しました",
                "確認ダイアログなしで即時反映（Undo 可能）。",
                "元に戻す",
                "optimistic-restore",
            );
            sync_toasts(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toast_action_clicked(move |id, token| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            if token.as_str() == "reorder-restore"
                && let Some(del) = st.last_deleted.take()
            {
                let title = del.item.title.clone();
                st.reorder.restore_at(del.index, del.item);
                st.toasts.push(
                    ToastSeverity::Success,
                    "削除を取り消しました",
                    format!("「{title}」を元の位置へ復元しました。"),
                    "",
                    "",
                );
                sync_dnd(&ui, &st);
            } else {
                st.toasts.push(
                    ToastSeverity::Info,
                    "Undo を実行しました",
                    "直前の操作をロールバックしました。",
                    "",
                    "",
                );
            }
            sync_toasts(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toast_dismissed(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&ui, &st);
        });
    }

    {
        let state = state.clone();
        ui.on_toast_hover_changed(move |paused| {
            state.borrow_mut().toasts.set_paused(paused);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_notification_center(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.toasts.mark_all_read();
            sync_toasts(&ui, &st);
            ui.set_notification_drawer_open(true);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_clear_notification_history(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.toasts.clear_history();
            sync_toasts(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_cycle_sync_state(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.sync_index = (st.sync_index + 1) % SYNC_STATES.len();
            ui.set_sync_state(SYNC_STATES[st.sync_index].into());
        });
    }

    // --- ReorderableList DragArea / DropArea ---
    ui.on_make_reorder_payload(|id| {
        let mut dt = DataTransfer::default();
        dt.set_plain_text(SharedString::from(format!("reorder:{id}")));
        dt
    });

    ui.on_make_reorder_drag_image(|_id| build_drag_preview_image([37, 99, 235, 235]));

    ui.on_can_accept_reorder(|dt| {
        dt.plain_text()
            .is_ok_and(|s| s.as_str().starts_with("reorder:"))
    });

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reorder_dropped(move |target_id, dt| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(payload) = dt.plain_text() else { return };
            let Some(drag_id) = payload.as_str().strip_prefix("reorder:") else { return };
            let mut st = state.borrow_mut();
            if st.reorder.move_by_id(drag_id, target_id.as_str()) {
                ui.set_status_text(SharedString::from(format!(
                    "Reordered {drag_id} -> {target_id}"
                )));
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reorder_move_up(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.reorder.move_up(idx as usize) {
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reorder_move_down(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.reorder.move_down(idx as usize) {
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reorder_optimistic_delete(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if let Some((idx, item)) = st.reorder.delete_optimistic(id.as_str()) {
                let title = item.title.clone();
                st.last_deleted = Some(DeletedReorderItem { index: idx, item });
                st.toasts.push(
                    ToastSeverity::Warning,
                    "リスト項目を削除しました",
                    format!("「{title}」を削除しました。"),
                    "元に戻す",
                    "reorder-restore",
                );
                sync_dnd(&ui, &st);
                sync_toasts(&ui, &st);
            }
        });
    }

    // --- KanbanBoard DragArea / DropArea + UndoStack ---
    ui.on_make_kanban_payload(|id| {
        let mut dt = DataTransfer::default();
        dt.set_plain_text(SharedString::from(format!("kanban:{id}")));
        dt
    });

    ui.on_make_kanban_drag_image(|_id| build_drag_preview_image([16, 185, 129, 235]));

    ui.on_can_accept_kanban(|dt| {
        dt.plain_text()
            .is_ok_and(|s| s.as_str().starts_with("kanban:"))
    });

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_kanban_dropped(move |target_col, dt| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(payload) = dt.plain_text() else { return };
            let Some(card_id) = payload.as_str().strip_prefix("kanban:") else { return };
            let mut st = state.borrow_mut();
            let before = st.kanban.snapshot();
            if st.kanban.move_card(card_id, target_col as usize) {
                let after = st.kanban.snapshot();
                st.kanban_undo.push(format!("Move {card_id}"), before, after);
                ui.set_status_text(SharedString::from(format!(
                    "Moved Kanban card {card_id} -> col {target_col}"
                )));
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_kanban_shift_card(move |card_id, delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let before = st.kanban.snapshot();
            if st.kanban.shift_card(card_id.as_str(), delta as isize) {
                let after = st.kanban.snapshot();
                st.kanban_undo.push(format!("Move {card_id}"), before, after);
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_undo_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if let Some(rec) = st.kanban_undo.undo() {
                st.kanban.restore(rec.before);
                sync_dnd(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_redo_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if let Some(rec) = st.kanban_undo.redo() {
                st.kanban.restore(rec.after);
                sync_dnd(&ui, &st);
            }
        });
    }

    // --- Pro Tools: 100k LogViewer + PropertyGrid ---
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_pro_log_level_selected(move |lvl| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            let parsed = match lvl.as_str() {
                "INFO" => Some(LogLevel::Info),
                "WARN" => Some(LogLevel::Warn),
                "ERROR" => Some(LogLevel::Error),
                _ => None,
            };
            st.logs.borrow_mut().set_level_filter(parsed);
            sync_logs(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_pro_log_query_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.logs.borrow_mut().set_query(q.as_str());
            sync_logs(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_pro_log_append_batch(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.logs.borrow_mut().append_live_batch(50);
            sync_logs(&ui, &st);
        });
    }

    {
        let state = state.clone();
        ui.on_pro_prop_toggle_bool(move |id| {
            let mut st = state.borrow_mut();
            st.props.toggle_bool(id.as_str());
            sync_props(&st);
        });
    }
    {
        let state = state.clone();
        ui.on_pro_prop_step_number(move |id, delta| {
            let mut st = state.borrow_mut();
            st.props.step_number(id.as_str(), delta);
            sync_props(&st);
        });
    }
    {
        let state = state.clone();
        ui.on_pro_prop_cycle_enum(move |id| {
            let mut st = state.borrow_mut();
            st.props.cycle_enum(id.as_str());
            sync_props(&st);
        });
    }
    {
        let state = state.clone();
        ui.on_pro_prop_commit_text(move |id, val| {
            let mut st = state.borrow_mut();
            st.props.set_text(id.as_str(), val.to_string());
            sync_props(&st);
        });
    }
}

fn to_toast_data(e: &ToastEntry) -> ToastItemData {
    ToastItemData {
        id: e.id as i32,
        severity: e.severity.as_str().into(),
        title: e.title.clone().into(),
        message: e.message.clone().into(),
        action_label: e.action_label.clone().into(),
        undo_token: e.undo_token.clone().into(),
        seq_label: e.seq_label.clone().into(),
    }
}

fn sync_toasts(ui: &ShowcaseWindow, st: &ProState) {
    st.active_toast_model.set_vec(
        st.toasts
            .active_toasts()
            .iter()
            .map(to_toast_data)
            .collect::<Vec<_>>(),
    );
    st.history_toast_model.set_vec(
        st.toasts
            .history()
            .iter()
            .map(to_toast_data)
            .collect::<Vec<_>>(),
    );
    ui.set_unread_notifications(st.toasts.unread_count() as i32);
    if st.toasts.has_active() {
        if !st.toast_timer.running() {
            let ui_weak = ui.as_weak();
            st.toast_timer
                .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                    let Some(ui) = ui_weak.upgrade() else { return };
                    let Some(st_rc) = ACTIVE_PRO_STATE
                        .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                    else {
                        return;
                    };
                    let mut st = st_rc.borrow_mut();
                    if st.toasts.tick(500) {
                        sync_toasts(&ui, &st);
                    }
                    if !st.toasts.has_active() {
                        st.toast_timer.stop();
                    }
                });
        }
    } else if st.toast_timer.running() {
        st.toast_timer.stop();
    }
}

fn to_kanban_item(c: &KanbanCard) -> KanbanCardItem {
    KanbanCardItem {
        id: c.id.clone().into(),
        title: c.title.clone().into(),
        tag: c.tag.clone().into(),
        column: c.column as i32,
    }
}

fn sync_dnd(ui: &ShowcaseWindow, st: &ProState) {
    let rows: Vec<ReorderRowItem> = st
        .reorder
        .items()
        .iter()
        .map(|i| ReorderRowItem {
            id: i.id.clone().into(),
            title: i.title.clone().into(),
            tag: i.tag.clone().into(),
        })
        .collect();
    st.reorder_model.set_vec(rows);

    st.backlog_model.set_vec(
        st.kanban
            .cards_in_column(0)
            .into_iter()
            .map(to_kanban_item)
            .collect::<Vec<_>>(),
    );
    st.progress_model.set_vec(
        st.kanban
            .cards_in_column(1)
            .into_iter()
            .map(to_kanban_item)
            .collect::<Vec<_>>(),
    );
    st.done_model.set_vec(
        st.kanban
            .cards_in_column(2)
            .into_iter()
            .map(to_kanban_item)
            .collect::<Vec<_>>(),
    );

    ui.set_can_undo(st.kanban_undo.can_undo());
    ui.set_can_redo(st.kanban_undo.can_redo());
    ui.set_undo_label(st.kanban_undo.undo_label().unwrap_or("").into());
    ui.set_redo_label(st.kanban_undo.redo_label().unwrap_or("").into());
}

fn sync_logs(ui: &ShowcaseWindow, st: &ProState) {
    let (visible, total, us, level_str) = {
        let logs = st.logs.borrow();
        (
            logs.visible_len(),
            logs.total_len(),
            logs.last_filter_us(),
            logs.level_filter().map(LogLevel::as_str).unwrap_or("ALL"),
        )
    };
    ui.set_pro_log_level(level_str.into());
    ui.set_pro_log_summary(SharedString::from(format!(
        "{visible} / {total} 行 ({:.2} ms)",
        us as f64 / 1000.0
    )));
    st.log_model.notify_reset();
}

fn sync_props(st: &ProState) {
    let rows: Vec<PropertyRowItem> = st
        .props
        .entries()
        .iter()
        .map(|p| PropertyRowItem {
            id: p.id.clone().into(),
            group: p.group.clone().into(),
            label: p.label.clone().into(),
            kind: p.kind.clone().into(),
            bool_val: p.bool_val,
            num_val: p.num_val,
            text_val: p.text_val.clone().into(),
        })
        .collect();
    st.prop_model.set_vec(rows);
}

fn build_drag_preview_image(accent: [u8; 4]) -> Image {
    const W: u32 = 164;
    const H: u32 = 34;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(W, H);
    let pixels = buf.make_mut_slice();

    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) as usize;
            let border = x < 2 || y < 2 || x >= W - 2 || y >= H - 2;
            let left_bar = (2..8).contains(&x) && (4..H - 4).contains(&y);
            let title_bar = (16..108).contains(&x) && (9..15).contains(&y);
            let sub_bar = (16..76).contains(&x) && (20..24).contains(&y);

            pixels[idx] = if border || left_bar {
                Rgba8Pixel::new(accent[0], accent[1], accent[2], accent[3])
            } else if title_bar {
                Rgba8Pixel::new(241, 245, 249, 235)
            } else if sub_bar {
                Rgba8Pixel::new(148, 163, 184, 210)
            } else {
                Rgba8Pixel::new(30, 41, 59, 220)
            };
        }
    }

    Image::from_rgba8(buf)
}
