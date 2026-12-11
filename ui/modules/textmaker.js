// Text-Maker Visual MDX Component Studio Drawer.

import { api, escapeHtml, hydrateRichContent, showToast } from './api.js';
import { getActiveEntry, state, TM_COMPONENTS } from './state.js';

let callbacks = {};

export function initTextMaker(cbs) {
  callbacks = cbs;

  document.querySelectorAll('[data-edit-mode]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      if (btn.dataset.editMode === 'instant' && state.tmDirty && state.tmMsgId) {
        await saveTextMakerMessage({ reload: true });
      }
      applyEditMode(btn.dataset.editMode);
    });
  });

  document.getElementById('tmCloseBtn').addEventListener('click', async () => {
    if (state.tmDirty && state.tmMsgId) {
      await saveTextMakerMessage({ reload: true });
    }
    applyEditMode('instant');
  });

  document.getElementById('tmSaveBtn').addEventListener('click', () => saveTextMakerMessage({ reload: true }));
  document.getElementById('tmNewMsgBtn').addEventListener('click', createAndEditNewTmMessage);
  document.getElementById('tmEmptyNewBtn').addEventListener('click', createAndEditNewTmMessage);

  document.getElementById('tmPrevBtn').addEventListener('click', () => {
    const msgs = getActiveEntry()?.messages || [];
    const idx = msgs.findIndex((m) => m.id === state.tmMsgId);
    if (idx > 0) openMessageInTextMaker(msgs[idx - 1].id);
  });

  document.getElementById('tmNextBtn').addEventListener('click', () => {
    const msgs = getActiveEntry()?.messages || [];
    const idx = msgs.findIndex((m) => m.id === state.tmMsgId);
    if (idx >= 0 && idx < msgs.length - 1) openMessageInTextMaker(msgs[idx + 1].id);
  });

  document.querySelectorAll('[data-tm-view]').forEach((btn) => {
    btn.addEventListener('click', () => applyTmView(btn.dataset.tmView));
  });

  document.querySelectorAll('#tmCatBar .cat-pill').forEach((pill) => {
    pill.addEventListener('click', () => {
      state.tmCategory = pill.dataset.cat;
      document.querySelectorAll('#tmCatBar .cat-pill').forEach((p) => p.classList.toggle('active', p === pill));
      renderTmPalette();
    });
  });

  document.getElementById('tmBuilderCancel').addEventListener('click', closeTmBuilder);
  document.getElementById('tmBuilderCancel2').addEventListener('click', closeTmBuilder);

  document.getElementById('tmBuilder').addEventListener('submit', (e) => {
    e.preventDefault();
    if (!state.tmActiveBuilder) return;
    const vals = {};
    document.querySelectorAll('#tmBuilderFields [data-field-key]').forEach((el) => {
      vals[el.dataset.fieldKey] = el.value.trim();
    });
    const snippet = state.tmActiveBuilder.build(vals);
    insertIntoTmEditor(snippet, Boolean(state.tmActiveBuilder.inline));
    closeTmBuilder();
  });

  document.getElementById('tmEditor').addEventListener('input', () => {
    state.tmDirty = true;
    document.getElementById('tmDirtyDot').hidden = false;
    scheduleTmPreview();
  });

  document.getElementById('tmEditor').addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      saveTextMakerMessage({ reload: true });
    } else if (e.key === 'Tab') {
      e.preventDefault();
      const ed = e.target;
      const s = ed.selectionStart;
      const end = ed.selectionEnd;
      ed.value = ed.value.slice(0, s) + '  ' + ed.value.slice(end);
      ed.setSelectionRange(s + 2, s + 2);
      state.tmDirty = true;
      document.getElementById('tmDirtyDot').hidden = false;
    }
  });

  renderTmPalette();
  applyTmView(state.tmView);
}

export function applyEditMode(mode) {
  state.editMode = mode === 'textmaker' ? 'textmaker' : 'instant';
  localStorage.setItem('oru-studio-edit-mode', state.editMode);

  const ws = document.getElementById('chatWorkspace');
  const tmPane = document.getElementById('textMakerPane');
  const tmHint = document.getElementById('tmHintBanner');
  const composerZone = document.getElementById('composerZone');
  const inspPane = document.getElementById('inspectorPane');
  const isTm = state.editMode === 'textmaker';

  document.getElementById('instantModeBtn').classList.toggle('active', !isTm);
  document.getElementById('textMakerModeBtn').classList.toggle('active', isTm);
  ws.classList.toggle('textmaker-open', isTm);
  tmPane.hidden = !isTm;
  tmHint.hidden = !isTm;
  composerZone.hidden = isTm;
  inspPane.hidden = isTm || !state.inspectorOpen;

  if (isTm) {
    syncTextMakerWithEntry();
  } else {
    closeTmBuilder();
    if (state.inspectorOpen) callbacks.renderInspector();
  }
  highlightSelectedBubble();
}

export function applyTmView(view) {
  state.tmView = ['split', 'write', 'preview'].includes(view) ? view : 'split';
  localStorage.setItem('oru-studio-tm-view', state.tmView);
  const split = document.getElementById('tmSplit');
  split.classList.remove('view-split', 'view-write', 'view-preview');
  split.classList.add(`view-${state.tmView}`);
  document.querySelectorAll('[data-tm-view]').forEach((b) => {
    b.classList.toggle('active', b.dataset.tmView === state.tmView);
  });
}

export function highlightSelectedBubble() {
  document.querySelectorAll('#messageStream .bubble').forEach((el) => {
    el.classList.toggle('tm-selected', state.editMode === 'textmaker' && el.dataset.msgId === state.tmMsgId);
  });
}

export async function openMessageInTextMaker(msgId) {
  if (state.tmDirty && state.tmMsgId && state.tmMsgId !== msgId) {
    await saveTextMakerMessage({ reload: false });
  }
  state.tmMsgId = msgId;
  if (state.editMode !== 'textmaker') {
    applyEditMode('textmaker');
  } else {
    syncTextMakerWithEntry();
    highlightSelectedBubble();
  }
}

export function syncTextMakerWithEntry() {
  if (state.editMode !== 'textmaker') return;
  const entry = getActiveEntry();
  const msgs = entry?.messages || [];
  if (!msgs.length) {
    state.tmMsgId = null;
    state.tmDirty = false;
    document.getElementById('tmEmpty').hidden = false;
    document.getElementById('tmBody').hidden = true;
    document.getElementById('tmMsgBadge').textContent = 'No notes yet';
    document.getElementById('tmDirtyDot').hidden = true;
    return;
  }

  let idx = msgs.findIndex((m) => m.id === state.tmMsgId);
  if (idx < 0) {
    idx = msgs.length - 1;
    state.tmMsgId = msgs[idx].id;
  }
  const msg = msgs[idx];
  document.getElementById('tmEmpty').hidden = true;
  document.getElementById('tmBody').hidden = false;
  document.getElementById('tmMsgBadge').textContent = `#${idx + 1} of ${msgs.length} · ${msg.kind}`;
  document.getElementById('tmPrevBtn').disabled = idx <= 0;
  document.getElementById('tmNextBtn').disabled = idx >= msgs.length - 1;

  document.getElementById('tmEditor').value = msg.body || '';
  state.tmDirty = false;
  document.getElementById('tmDirtyDot').hidden = true;
  highlightSelectedBubble();
  refreshTmLivePreview();
}

export async function refreshTmLivePreview() {
  if (!state.book) return;
  const body = document.getElementById('tmEditor').value;
  const preview = document.getElementById('tmPreview');
  if (!body.trim()) {
    preview.innerHTML = '<p class="muted">Live interactive preview appears here as you write or insert MDX components...</p>';
    return;
  }
  try {
    const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/render-preview`, {
      method: 'POST',
      body: JSON.stringify({ body }),
    });
    preview.innerHTML = res.html || '';
    hydrateRichContent(preview, { onWikiClick: (slug) => callbacks.jumpToTopic(slug) });
  } catch {
    preview.textContent = body;
  }
}

function scheduleTmPreview() {
  clearTimeout(state.tmPreviewTimer);
  state.tmPreviewTimer = setTimeout(refreshTmLivePreview, 130);
}

export async function saveTextMakerMessage({ reload = true } = {}) {
  if (!state.book || !state.entrySlug || !state.tmMsgId) return;
  const body = document.getElementById('tmEditor').value;
  const bookSlug = state.book.meta.slug;
  await api(
    `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(state.entrySlug)}/messages/${encodeURIComponent(state.tmMsgId)}`,
    { method: 'PUT', body: JSON.stringify({ body }) }
  );
  state.tmDirty = false;
  document.getElementById('tmDirtyDot').hidden = true;
  const saveBtn = document.getElementById('tmSaveBtn');
  saveBtn.textContent = '✓ Saved';
  setTimeout(() => {
    saveBtn.textContent = 'Save';
  }, 950);
  if (reload) {
    await callbacks.reloadCurrentBook({ preserveScroll: true });
  }
}

async function createAndEditNewTmMessage() {
  if (!state.book || !state.entrySlug) return;
  if (state.tmDirty && state.tmMsgId) {
    await saveTextMakerMessage({ reload: false });
  }
  const bookSlug = state.book.meta.slug;
  const updatedEntry = await api(
    `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(state.entrySlug)}/messages`,
    { method: 'POST', body: JSON.stringify({ kind: 'text', body: '' }) }
  );
  const newest = updatedEntry.messages?.[updatedEntry.messages.length - 1];
  if (newest) state.tmMsgId = newest.id;
  await callbacks.reloadCurrentBook();
  document.getElementById('tmEditor')?.focus();
  showToast('Created new rich note');
}

function renderTmPalette() {
  const grid = document.getElementById('tmCompGrid');
  if (!grid) return;
  const items = TM_COMPONENTS.filter((c) => state.tmCategory === 'all' || c.cat === state.tmCategory);
  grid.innerHTML = '';
  for (const comp of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tm-comp-btn ${state.tmActiveBuilder?.id === comp.id ? 'active' : ''}`;
    btn.innerHTML = `<span>${comp.icon}</span><span>${escapeHtml(comp.label)}</span>`;
    btn.addEventListener('click', () => handleTmComponentPick(comp));
    grid.appendChild(btn);
  }
}

function insertIntoTmEditor(snippet, isInline = false) {
  const ed = document.getElementById('tmEditor');
  const start = state.tmSelStart ?? ed.selectionStart ?? ed.value.length;
  const end = state.tmSelEnd ?? ed.selectionEnd ?? start;
  const before = ed.value.slice(0, start);
  const after = ed.value.slice(end);
  const padBefore = !isInline && before.length > 0 && !before.endsWith('\n\n')
    ? before.endsWith('\n') ? '\n' : '\n\n'
    : '';
  const padAfter = !isInline && after.length > 0 && !after.startsWith('\n') ? '\n\n' : !isInline ? '\n' : '';
  const full = `${padBefore}${snippet}${padAfter}`;
  ed.value = before + full + after;
  const caret = before.length + full.length;
  ed.focus();
  ed.setSelectionRange(caret, caret);
  state.tmSelStart = caret;
  state.tmSelEnd = caret;
  state.tmDirty = true;
  document.getElementById('tmDirtyDot').hidden = false;
  refreshTmLivePreview();
}

function handleTmComponentPick(comp) {
  const ed = document.getElementById('tmEditor');
  state.tmSelStart = ed.selectionStart ?? ed.value.length;
  state.tmSelEnd = ed.selectionEnd ?? state.tmSelStart;
  const selected = ed.value.slice(state.tmSelStart, state.tmSelEnd);

  if (selected.trim() && comp.quickWrap) {
    insertIntoTmEditor(comp.quickWrap(selected), true);
    closeTmBuilder();
    return;
  }
  openTmBuilder(comp, selected);
}

function openTmBuilder(comp, selectedText = '') {
  state.tmActiveBuilder = comp;
  renderTmPalette();
  const form = document.getElementById('tmBuilder');
  const fieldsEl = document.getElementById('tmBuilderFields');
  document.getElementById('tmBuilderTitle').textContent = `${comp.icon} Insert ${comp.label}`;
  fieldsEl.innerHTML = '';

  for (const f of comp.fields) {
    const label = document.createElement('label');
    if (f.spanFull) label.className = 'span-full';
    const sp = document.createElement('span');
    sp.textContent = f.label;
    label.appendChild(sp);

    let ctrl;
    if (f.type === 'select') {
      ctrl = document.createElement('select');
      ctrl.innerHTML = f.options.map((o) => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join('');
      ctrl.value = f.default || f.options[0];
    } else if (f.type === 'entry-select') {
      ctrl = document.createElement('select');
      const entries = state.book?.entries || [];
      ctrl.innerHTML = entries
        .map((e) => `<option value="${escapeHtml(e.slug)}">${escapeHtml(e.icon)} ${escapeHtml(e.title)} (${escapeHtml(e.slug)})</option>`)
        .join('');
      const other = entries.find((e) => e.slug !== state.entrySlug) || entries[0];
      if (other) ctrl.value = other.slug;
    } else if (f.type === 'textarea') {
      ctrl = document.createElement('textarea');
      ctrl.rows = 3;
      ctrl.value = f.key === 'body' && selectedText.trim() ? selectedText : f.default || '';
    } else {
      ctrl = document.createElement('input');
      ctrl.type = 'text';
      ctrl.value = (f.key === 'body' || f.key === 'label') && selectedText.trim() ? selectedText : f.default || '';
    }
    ctrl.dataset.fieldKey = f.key;
    label.appendChild(ctrl);
    fieldsEl.appendChild(label);
  }
  form.hidden = false;
  fieldsEl.querySelector('input, textarea, select')?.focus();
}

export function closeTmBuilder() {
  state.tmActiveBuilder = null;
  document.getElementById('tmBuilder').hidden = true;
  renderTmPalette();
}
