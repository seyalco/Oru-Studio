// Secondary Workspaces: Daily Journal Calendar Heatmap, Media Vault, Built-in .oru Book Viewer,
// Publish & Delta Sync, Mobile LAN Companion, and Book/Studio Settings.

import { api, escapeHtml, formatBytes, formatDateHeading, formatRelativeTime, openLightbox, showToast } from './api.js';
import { state } from './state.js';

let callbacks = {};

export function initSecondaryViews(cbs) {
  callbacks = cbs;

  // Journal calendar nav
  document.getElementById('calPrevBtn').addEventListener('click', () => {
    state.calMonth -= 1;
    if (state.calMonth < 0) { state.calMonth = 11; state.calYear -= 1; }
    renderJournalView();
  });
  document.getElementById('calNextBtn').addEventListener('click', () => {
    state.calMonth += 1;
    if (state.calMonth > 11) { state.calMonth = 0; state.calYear += 1; }
    renderJournalView();
  });
  document.getElementById('journalTodayBtn').addEventListener('click', () => {
    const now = new Date();
    state.calYear = now.getFullYear();
    state.calMonth = now.getMonth();
    state.selectedJournalDay = now.toISOString().slice(0, 10);
    renderJournalView();
  });

  // Media Vault filters
  document.querySelectorAll('#mediaFilterBar .cat-pill').forEach((p) => {
    p.addEventListener('click', () => {
      state.mediaFilter = p.dataset.mcat;
      document.querySelectorAll('#mediaFilterBar .cat-pill').forEach((x) => x.classList.toggle('active', x === p));
      renderMediaVault();
    });
  });

  // Built-in .oru Viewer controls
  document.getElementById('rebuildViewerBtn').addEventListener('click', compileAndLoadViewer);
  document.getElementById('viewerLocaleSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
  document.getElementById('viewerTocSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
  const setViewport = (cls, activeId) => {
    const f = document.getElementById('builtinViewerFrame');
    f.classList.remove('mobile-preview', 'tablet-preview');
    if (cls) f.classList.add(cls);
    ['vpDesktopBtn', 'vpTabletBtn', 'vpMobileBtn'].forEach((id) => {
      document.getElementById(id).classList.toggle('active-pill', id === activeId);
    });
  };
  document.getElementById('vpDesktopBtn').addEventListener('click', () => setViewport(null, 'vpDesktopBtn'));
  document.getElementById('vpTabletBtn').addEventListener('click', () => setViewport('tablet-preview', 'vpTabletBtn'));
  document.getElementById('vpMobileBtn').addEventListener('click', () => setViewport('mobile-preview', 'vpMobileBtn'));

  // window.oru postMessage RPC bridge for Built-in Viewer
  window.addEventListener('message', async (ev) => {
    const frame = document.getElementById('builtinViewerFrame');
    if (!frame || ev.source !== frame.contentWindow || !state.book) return;
    const msg = ev.data;
    if (!msg || msg.type !== 'oru:rpc' || typeof msg.id !== 'string') return;
    const slug = state.book.meta.slug;
    const reply = (p) => frame.contentWindow?.postMessage({ type: 'oru:rpc-result', id: msg.id, ...p }, '*');
    try {
      let result = null;
      if (msg.method === 'getState') {
        const d = await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`);
        result = d.value ?? null;
      } else if (msg.method === 'setState') {
        await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`, {
          method: 'PUT',
          body: JSON.stringify({ value: msg.params?.value ?? null }),
        });
      } else if (msg.method === 'deleteState') {
        await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`, { method: 'DELETE' });
      }
      reply({ result });
    } catch (err) {
      reply({ error: err.message });
    }
  });

  // Publish & Delta Sync forms
  document.getElementById('pubTransport').addEventListener('change', updateTransportVisibility);
  document.getElementById('publishConfigForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const meta = {
      ...state.book.meta,
      publish: {
        public_base_url: document.getElementById('pubBaseUrl').value.trim(),
        transport: document.getElementById('pubTransport').value,
        rclone_remote: document.getElementById('pubRcloneRemote').value.trim(),
        local_target_dir: document.getElementById('pubLocalDir').value.trim(),
        delta_sync: document.getElementById('pubDeltaSync').checked,
        upload_full_oru: document.getElementById('pubUploadFullOru').checked,
        auto_bump_edition: document.getElementById('pubAutoBump').checked,
      },
    };
    await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, { method: 'PUT', body: JSON.stringify(meta) });
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    document.getElementById('publishLog').textContent = '✓ Sync settings saved.';
    showToast('Sync settings saved');
  });

  document.getElementById('publishRunForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const log = document.getElementById('publishLog');
    log.textContent = 'Building .oru + delta objects + subscription feed...';
    try {
      const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/publish`, {
        method: 'POST',
        body: JSON.stringify({
          mode: document.getElementById('pubMode').value,
          single_html: document.getElementById('pubSingleHtml').checked,
          sync_remote: document.getElementById('pubSyncRemote').checked,
          changelog: document.getElementById('pubChangelog').value.trim() || null,
        }),
      });
      log.textContent = JSON.stringify(res, null, 2);
      if (res.subscribe_link) {
        document.getElementById('subLinkBox').hidden = false;
        document.getElementById('subLinkCode').textContent = res.subscribe_link;
      }
      await callbacks.reloadCurrentBook({ preserveScroll: true });
      showToast(`Published v${res.edition}`);
    } catch (err) {
      log.textContent = `Publish failed: ${err.message}`;
    }
  });

  document.getElementById('copySubLinkBtn').addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('subLinkCode').textContent || '');
    showToast('Copied subscription link');
  });

  // Mobile LAN controls
  document.getElementById('enableLanBtn').addEventListener('click', async () => {
    try { renderLanStatus(await api('/api/lan/enable', { method: 'POST' })); }
    catch (err) { showToast(err.message); }
  });
  document.getElementById('disableLanBtn').addEventListener('click', async () => {
    try { renderLanStatus(await api('/api/lan/disable', { method: 'POST' })); }
    catch (err) { showToast(err.message); }
  });
  document.getElementById('copyLanUrlBtn').addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('lanPairUrl').textContent || '');
    showToast('Copied Mobile LAN pairing URL');
  });

  // Settings controls
  document.getElementById('uiLangSelect').addEventListener('change', (e) => callbacks.applyLang(e.target.value));
  const scSel = document.getElementById('sendShortcutSelect');
  scSel.value = state.sendShortcut;
  scSel.addEventListener('change', (e) => {
    state.sendShortcut = e.target.value;
    localStorage.setItem('oru-studio-send-shortcut', state.sendShortcut);
    showToast('Send shortcut updated');
  });

  document.getElementById('bookSettingsForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const origins = document.getElementById('setOrigins').value.split(',').map((s) => s.trim()).filter(Boolean);
    const folders = document.getElementById('setFolders').value.split(',').map((s) => s.trim()).filter(Boolean);
    const meta = {
      ...state.book.meta,
      title: document.getElementById('setTitle').value.trim(),
      description: document.getElementById('setDesc').value.trim(),
      author: document.getElementById('setAuthor').value.trim(),
      edition: document.getElementById('setEdition').value.trim(),
      accent_color: document.getElementById('setAccent').value,
      default_locale: document.getElementById('setLocale').value,
      folders: folders.length ? folders : ['Journal', 'Projects', 'Ideas'],
      allowed_origins: origins,
    };
    await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, { method: 'PUT', body: JSON.stringify(meta) });
    document.getElementById('settingsSavedMsg').textContent = '✓ Saved';
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    showToast('Book settings saved');
  });
}

// DAILY JOURNAL & ACTIVITY CALENDAR VIEW
export function renderJournalView() {
  if (!state.book) return;
  const byDay = new Map();
  for (const e of state.book.entries || []) {
    for (const m of e.messages || []) {
      const day = (m.created_at || '').slice(0, 10);
      if (!day) continue;
      if (!byDay.has(day)) byDay.set(day, []);
      byDay.get(day).push({ entry: e, msg: m });
    }
  }

  const monthDate = new Date(state.calYear, state.calMonth, 1);
  document.getElementById('calMonthLabel').textContent = monthDate.toLocaleDateString([], {
    month: 'long',
    year: 'numeric',
  });

  const grid = document.getElementById('calDaysGrid');
  grid.innerHTML = '';
  const firstDow = monthDate.getDay();
  const daysInMonth = new Date(state.calYear, state.calMonth + 1, 0).getDate();
  for (let i = 0; i < firstDow; i++) {
    const empty = document.createElement('div');
    empty.className = 'cal-day empty';
    grid.appendChild(empty);
  }
  for (let d = 1; d <= daysInMonth; d++) {
    const iso = `${state.calYear}-${String(state.calMonth + 1).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
    const count = byDay.get(iso)?.length || 0;
    const cls = count >= 6 ? 'has-6' : count >= 3 ? 'has-3' : count >= 1 ? 'has-1' : '';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `cal-day ${cls} ${state.selectedJournalDay === iso ? 'selected' : ''}`;
    btn.title = `${iso}: ${count} note(s)`;
    btn.textContent = String(d);
    btn.addEventListener('click', () => {
      state.selectedJournalDay = iso;
      renderJournalView();
    });
    grid.appendChild(btn);
  }

  // Render feed for selected day
  const items = (byDay.get(state.selectedJournalDay) || []).sort((a, b) =>
    (a.msg.created_at || '').localeCompare(b.msg.created_at || '')
  );
  document.getElementById('journalDayTitle').textContent = formatDateHeading(state.selectedJournalDay);
  document.getElementById('journalDayCount').textContent = `${items.length} note(s)`;
  const feed = document.getElementById('journalDayFeed');
  feed.innerHTML = '';

  if (!items.length) {
    feed.innerHTML = '<div class="muted">No notes logged on this date. Pick a highlighted day on the calendar or capture a new thought in Topics.</div>';
    return;
  }

  for (const { entry, msg } of items) {
    const card = document.createElement('button');
    card.type = 'button';
    card.className = 'insp-item';
    card.innerHTML = `
      <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;">
        <strong>${escapeHtml(entry.icon)} ${escapeHtml(entry.title)}</strong>
        <span class="sub">${escapeHtml(formatRelativeTime(msg.created_at))} · ${escapeHtml(msg.kind)}</span>
      </div>
      <div dir="auto" style="color:var(--fg-soft);">${escapeHtml((msg.body || msg.media_name || 'Media note').slice(0, 220))}</div>
    `;
    card.addEventListener('click', () => callbacks.jumpToTopic(entry.slug, msg.id));
    feed.appendChild(card);
  }
}

// MEDIA & VOICE VAULT VIEW
export function renderMediaVault() {
  const grid = document.getElementById('mediaVaultGrid');
  if (!grid || !state.book) return;
  const bookSlug = state.book.meta.slug;
  const items = (state.book.media || []).filter((m) =>
    state.mediaFilter === 'all' ? true : m.kind === state.mediaFilter
  );

  grid.innerHTML = '';
  if (!items.length) {
    grid.innerHTML = '<div class="muted">No media files in this filter yet. Record voice memos or drag photos into any topic!</div>';
    return;
  }

  for (const m of items) {
    const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(m.filename)}`;
    const card = document.createElement('div');
    card.className = 'vault-card';
    let thumb = `<div class="vault-thumb">📎</div>`;
    if (m.kind === 'image') {
      thumb = `<div class="vault-thumb"><img src="${src}" alt="${escapeHtml(m.filename)}" loading="lazy" /></div>`;
    } else if (m.kind === 'audio') {
      thumb = `<div class="vault-thumb" style="flex-direction:column;padding:0.6rem;gap:0.4rem;"><span>🎙️</span><audio controls src="${src}" style="width:100%;height:32px;"></audio></div>`;
    } else if (m.kind === 'video') {
      thumb = `<div class="vault-thumb"><video controls src="${src}" style="width:100%;height:100%;"></video></div>`;
    }
    card.innerHTML = `
      ${thumb}
      <div class="vault-card-body">
        <strong style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis;" title="${escapeHtml(m.filename)}">${escapeHtml(m.filename)}</strong>
        <div style="display:flex;justify-content:space-between;align-items:center;">
          <span class="sub">${escapeHtml(m.kind)} · ${formatBytes(m.size_bytes)}</span>
          <a href="${src}" download class="tiny-btn">⬇</a>
        </div>
      </div>
    `;
    const img = card.querySelector('img');
    if (img) img.addEventListener('click', () => openLightbox(src));
    grid.appendChild(card);
  }
}

// BUILT-IN .ORU VIEWER
export async function compileAndLoadViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  const res = await api(`/api/books/${encodeURIComponent(slug)}/build-viewer`, { method: 'POST' });
  state.viewerManifest = res.manifest;
  document.getElementById('viewerHashInfo').textContent = `${(res.size_bytes / 1024).toFixed(1)} KB · sha256:${res.sha256.slice(0, 12)}`;

  const locSel = document.getElementById('viewerLocaleSelect');
  const locs = Object.entries(res.manifest.locales || {});
  if (locs.length > 1) {
    locSel.hidden = false;
    locSel.innerHTML = locs.map(([c, l]) => `<option value="${escapeHtml(l.entry)}">${escapeHtml(l.label)} (${escapeHtml(c)})</option>`).join('');
  } else {
    locSel.hidden = true;
  }

  const tocSel = document.getElementById('viewerTocSelect');
  const tocs = res.manifest.toc || [];
  if (tocs.length) {
    tocSel.hidden = false;
    tocSel.innerHTML =
      `<option value="${escapeHtml(res.entry)}">Home / Topics Index</option>` +
      tocs.map((t) => `<option value="${escapeHtml(t.path)}">${escapeHtml(t.title)}</option>`).join('');
  } else {
    tocSel.hidden = true;
  }

  loadViewerPath(res.entry);
}

function loadViewerPath(archivePath) {
  if (!state.book) return;
  const clean = String(archivePath || '').replace(/^\/+/, '');
  document.getElementById('builtinViewerFrame').src = `/viewer/${encodeURIComponent(state.book.meta.slug)}/${clean}`;
}

export function populateForms() {
  if (!state.book) return;
  const m = state.book.meta;
  document.getElementById('bookTitleLabel').textContent = m.title;
  document.getElementById('bookMetaSub').textContent = `v${m.edition} · ${state.book.entries.length} topics`;

  document.getElementById('setTitle').value = m.title;
  document.getElementById('setDesc').value = m.description || '';
  document.getElementById('setAuthor').value = m.author || '';
  document.getElementById('setEdition').value = m.edition || '0.1.0';
  document.getElementById('setAccent').value = m.accent_color || '#6366f1';
  document.getElementById('setLocale').value = m.default_locale || 'en';
  document.getElementById('setFolders').value = (m.folders || ['Journal', 'Projects', 'Ideas']).join(', ');
  document.getElementById('setOrigins').value = (m.allowed_origins || []).join(', ');

  const p = m.publish || {};
  document.getElementById('pubBaseUrl').value = p.public_base_url || '';
  document.getElementById('pubTransport').value = p.transport || 'none';
  document.getElementById('pubRcloneRemote').value = p.rclone_remote || '';
  document.getElementById('pubLocalDir').value = p.local_target_dir || '';
  document.getElementById('pubDeltaSync').checked = p.delta_sync !== false;
  document.getElementById('pubUploadFullOru').checked = p.upload_full_oru !== false;
  document.getElementById('pubAutoBump').checked = p.auto_bump_edition !== false;
  updateTransportVisibility();
}

function updateTransportVisibility() {
  const t = document.getElementById('pubTransport').value;
  document.getElementById('rcloneField').hidden = t !== 'rclone';
  document.getElementById('localDirField').hidden = t !== 'local_folder';
}

export async function refreshLanStatus() {
  try {
    renderLanStatus(await api('/api/lan/status'));
  } catch (err) {
    document.getElementById('lanStatusText').textContent = err.message;
  }
}

function renderLanStatus(st) {
  document.getElementById('lanStatusText').textContent = st.enabled
    ? `LAN Active on port ${st.port} · Paired sessions: ${st.active_sessions}`
    : 'Mobile LAN Access is currently disabled (strict 127.0.0.1 loopback only).';
  const code = document.getElementById('lanPairUrl');
  const copy = document.getElementById('copyLanUrlBtn');
  if (st.enabled && st.pair_url) {
    code.hidden = false;
    copy.hidden = false;
    code.textContent = st.pair_url;
  } else {
    code.hidden = true;
    copy.hidden = true;
  }
}
