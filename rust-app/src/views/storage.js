// Раздел настроек «Хранилище»: сколько места занято, удаление моделей, перенос папки данных.

import { h, clear, row, confirmDialog, formatBytes } from "../ui.js";
import { icon } from "../icons.js";
import { api, listen, pickFolder } from "../api.js";
import { actions, notify } from "../actions.js";
import { T } from "../strings.js";

const GROUPS = ["records", "models", "engine"];

/** Окно с ходом переноса: полоса, проценты и «Отмена». Возвращает управление окном. */
function progressDialog({ title, onCancel }) {
  const bar = h("div.progress__bar");
  const text = h("p.muted.t-subtitle", { role: "status" }, T.storage.moving);
  const cancel = h("button.btn", { type: "button", onclick: onCancel }, T.storage.cancel);
  const box = h("div.modal__box", { role: "alertdialog", "aria-modal": "true", "aria-label": title },
    h("h2.t-title-20", null, title),
    h("div.progress", null, bar),
    text,
    h("div.modal__actions", null, cancel),
  );
  const overlay = h("div.modal", null, box);
  document.body.append(overlay);
  cancel.focus();
  return {
    update(done, total) {
      const percent = total ? Math.min(100, Math.floor((done / total) * 100)) : 0;
      bar.style.width = `${percent}%`;
      text.textContent = T.storage.progress(formatBytes(done), formatBytes(total), percent);
    },
    message(t) {
      text.textContent = t;
      cancel.hidden = true;
    },
    close: () => overlay.remove(),
  };
}

export function createStorageGroup() {
  const el = h("section.group");
  let usage = null;
  let location = null;
  let working = false;

  async function load() {
    try {
      [usage, location] = await Promise.all([api.storageUsage(), api.dataLocation()]);
    } catch (e) {
      notify(e?.message ?? e);
      return;
    }
    render();
  }

  async function remove(item) {
    if (working) return;
    const ok = await confirmDialog({
      title: T.storage.deleteTitle(item.title),
      text: item.in_use ? T.storage.deleteInUse(formatBytes(item.bytes)) : T.storage.deleteText(formatBytes(item.bytes)),
      confirm: T.storage.delete,
      cancel: T.confirmDelete.cancel,
      danger: true,
    });
    if (!ok) return;
    working = true;
    try {
      const freed = await api.deleteStorageItem(item.id);
      notify(T.storage.deleted(item.title, formatBytes(freed)));
      actions.setupRefresh();
    } catch (e) {
      notify(e?.message ?? e);
    }
    working = false;
    await load();
  }

  /** Переносит данные в `dest` (без него — в папку по умолчанию), затем перезапускает приложение. */
  async function move(dest) {
    if (working) return;
    working = true;
    const dialog = progressDialog({ title: T.storage.moveTitle, onCancel: () => api.cancelMove() });
    const off = await listen("storage_move", ({ done, total }) => dialog.update(done, total));
    try {
      const leftovers = await api.moveData(dest);
      dialog.message(T.storage.restarting);
      if (leftovers.length) notify(T.storage.leftovers(leftovers.join("; ")));
      setTimeout(() => api.restartApp(), 1800);
      return;
    } catch (e) {
      dialog.close();
      notify(e?.message ?? e);
    } finally {
      off?.();
    }
    working = false;
  }

  async function chooseFolder() {
    let dest;
    try {
      dest = await pickFolder();
    } catch (e) {
      notify(e?.message ?? e);
      return;
    }
    if (!dest) return;
    const ok = await confirmDialog({
      title: T.storage.moveConfirmTitle,
      text: T.storage.moveConfirmText(dest, formatBytes(usage.total_bytes)),
      confirm: T.storage.moveConfirm,
      cancel: T.confirmDelete.cancel,
    });
    if (ok) move(dest);
  }

  async function resetFolder() {
    const ok = await confirmDialog({
      title: T.storage.resetTitle,
      text: T.storage.resetText(location.default_path, formatBytes(usage.total_bytes)),
      confirm: T.storage.moveConfirm,
      cancel: T.confirmDelete.cancel,
    });
    if (ok) move(null);
  }

  function itemRow(item) {
    const status = item.in_use ? h("span.chip.chip--blue", null, T.storage.inUse) : null;
    const control = [
      h("span.t-subtitle.muted.size", null, formatBytes(item.bytes)),
      item.removable
        ? h("button.btn.btn--icon", { type: "button", "aria-label": T.storage.deleteTitle(item.title), title: T.storage.delete, onclick: () => remove(item) }, icon("bin", 20))
        : null,
    ];
    return row(h("span.row__title", null, item.title, status), null, control);
  }

  function render() {
    if (!usage) return;
    clear(el);
    el.append(h("h2.group__title.t-title-20", null, T.settings.groups.storage));
    el.append(row(T.storage.total, usage.free_bytes != null ? T.storage.free(formatBytes(usage.free_bytes)) : null, h("strong", null, formatBytes(usage.total_bytes))));
    for (const group of GROUPS) {
      const items = usage.items.filter((i) => i.group === group);
      if (!items.length) continue;
      el.append(h("div.group__sub.t-caption.muted", null, T.storage.groups[group]));
      el.append(...items.map(itemRow));
    }
    const folderHint = location.env_override ? T.storage.envOverride : location.path;
    const buttons = [
      h("button.btn", { type: "button", disabled: location.env_override || working, onclick: chooseFolder }, T.storage.change),
      location.custom && !location.env_override
        ? h("button.btn", { type: "button", disabled: working, onclick: resetFolder }, T.storage.reset)
        : null,
    ];
    el.append(row(T.storage.folder, folderHint, buttons));
  }

  load();
  return { el, refresh: load };
}
