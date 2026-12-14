// Secondary Workspaces: Daily Journal Calendar Heatmap, Media Vault, Built-in .oru Book Viewer,
// Publish & Delta Sync, Mobile LAN Companion, and Book/Studio Settings.

import {
  api,
  arrayBufferToBase64,
  escapeHtml,
  formatBytes,
  effectiveAt,
  formatCountdown,
  formatDateHeading,
  formatLocalDateTime,
  formatLocalTime,
  formatRelativeTime,
  isUpcoming,
  localDayKey,
  openLightbox,
  showToast,
} from './api.js';
import { renderStagedTimeBanner, sendNowMessage, openScheduleModal } from './stream.js';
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
    state.selectedJournalDay = localDayKey(now);
    state.journalFilter = 'day';
    renderJournalView();
  });

  // Segmented filter: the clicked day vs the cross-topic upcoming agenda.
  document.querySelectorAll('#journalFilterBar .seg-btn').forEach((b) => {
    b.addEventListener('click', () => {
      state.journalFilter = b.dataset.jfilter;
      renderJournalView();
    });
  });

  // Skip ahead to the next month that actually holds queued notes.
  document.getElementById('journalNextUpcomingBtn').addEventListener('click', () => {
    const target = nextUpcomingMonth(state.calYear, state.calMonth);
    if (!target) {
      showToast('No queued notes ahead — schedule one with 🕒 next to Send');
      return;
    }
    state.calYear = target.y;
    state.calMonth = target.m;
    renderJournalView();
  });

  // Media Vault filters
  document.querySelectorAll('#mediaFilterBar .cat-pill').forEach((p) => {
    p.addEventListener('click', () => {
      state.mediaFilter = p.dataset.mcat;
      state.mediaVisibleCount = 60;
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
          include_upcoming: document.getElementById('pubIncludeUpcoming').checked,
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

  initDeviceSync();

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
function pad2(n) {
  return String(n).padStart(2, '0');
}

/** Every note in the book bucketed by the viewer's LOCAL calendar day (backed by lightweight /journal). */
function collectJournalBuckets() {
  const logged = new Map();
  const upcoming = new Map();
  const now = Date.now();
  const items = state.journalItems || [];
  for (const it of items) {
    const entry = { slug: it.entry_slug, title: it.entry_title, icon: it.entry_icon };
    const msg = {
      id: it.id,
      kind: it.kind,
      body: it.snippet || '',
      media_name: it.media_name || null,
      created_at: it.created_at,
      scheduled_for: it.scheduled_for || null,
    };
    const day = localDayKey(effectiveAt(msg));
    if (!day) continue;
    const bucket = isUpcoming(msg, now) ? upcoming : logged;
    if (!bucket.has(day)) bucket.set(day, []);
    bucket.get(day).push({ entry, msg });
  }
  const byTime = (a, b) => effectiveAt(a.msg).localeCompare(effectiveAt(b.msg));
  logged.forEach((v) => v.sort(byTime));
  upcoming.forEach((v) => v.sort(byTime));
  return { logged, upcoming };
}

/** Next month (searched forward, then backward) that holds a queued note. */
function nextUpcomingMonth(fromYear, fromMonth) {
  if (!state.book) return null;
  const days = new Set();
  const now = Date.now();
  for (const it of state.journalItems || []) {
    if (isUpcoming(it, now)) days.add(localDayKey(effectiveAt(it)));
  }
  if (!days.size) return null;

  for (const dir of [1, -1]) {
    let y = fromYear;
    let m = fromMonth;
    for (let i = 0; i < 24; i++) {
      m += dir;
      if (m > 11) { m = 0; y += 1; }
      if (m < 0) { m = 11; y -= 1; }
      const prefix = `${y}-${pad2(m + 1)}-`;
      for (const day of days) {
        if (day.startsWith(prefix)) return { y, m };
      }
    }
  }
  return null;
}

/** Stage a note for the given calendar day and drop the user into the composer. */
async function scheduleNoteForDay(iso) {
  const entries = state.book?.entries || [];
  if (!entries.length) {
    showToast('Create a topic first — notes live inside a topic.');
    return;
  }
  if (!state.entrySlug || !entries.some((e) => e.slug === state.entrySlug)) {
    await callbacks.selectEntry(entries[0].slug);
  }

  if (iso === localDayKey(new Date())) {
    // Today: queue the next full hour, but never roll past midnight.
    const nextHour = new Date(Date.now() + 3600e3);
    state.stagedTimestamp = localDayKey(nextHour) === iso ? nextHour.toISOString() : null;
  } else {
    const [y, m, d] = iso.split('-').map(Number);
    const at = new Date(y, m - 1, d, 9, 0, 0, 0);
    state.stagedTimestamp = at.toISOString();
  }

  renderStagedTimeBanner();
  callbacks.switchMode('notebook');
  setTimeout(() => document.getElementById('composerInput')?.focus(), 60);
  showToast(
    state.stagedTimestamp
      ? `🕒 Staged for ${formatLocalDateTime(state.stagedTimestamp)}`
      : 'Composer ready — it is already too late today to queue another hour'
  );
}

function renderCalendarGrid(logged, upcoming, todayKey) {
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

  let monthUpcoming = 0;
  for (let d = 1; d <= daysInMonth; d++) {
    const iso = `${state.calYear}-${pad2(state.calMonth + 1)}-${pad2(d)}`;
    const loggedCount = logged.get(iso)?.length || 0;
    const upCount = upcoming.get(iso)?.length || 0;
    monthUpcoming += upCount;

    const level = loggedCount >= 6 ? 'has-6' : loggedCount >= 3 ? 'has-3' : loggedCount >= 1 ? 'has-1' : '';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = [
      'cal-day',
      level,
      iso === todayKey ? 'is-today' : '',
      upCount ? 'has-upcoming' : '',
      iso === state.selectedJournalDay ? 'selected' : '',
    ].filter(Boolean).join(' ');
    btn.title = upCount
      ? `${iso}: ${loggedCount} logged · ${upCount} scheduled`
      : `${iso}: ${loggedCount} note(s)`;
    btn.innerHTML = `${d}${upCount ? `<span class="cal-up-badge">${upCount}</span>` : ''}`;
    btn.addEventListener('click', () => {
      state.selectedJournalDay = iso;
      state.journalFilter = 'day';
      renderJournalView();
    });
    grid.appendChild(btn);
  }

  // Offer a shortcut to the next month with queued notes when this one has none.
  document.getElementById('journalNextUpcomingBtn').hidden = monthUpcoming > 0;
}

function renderSelectedDay(logged, upcoming) {
  const iso = state.selectedJournalDay;
  const items = [...(logged.get(iso) || []), ...(upcoming.get(iso) || [])].sort((a, b) =>
    effectiveAt(a.msg).localeCompare(effectiveAt(b.msg))
  );

  document.getElementById('journalDayTitle').textContent = formatDateHeading(iso);
  document.getElementById('journalDayCount').textContent = `${items.length} note(s)`;

  const actions = document.getElementById('journalDayActions');
  actions.innerHTML = '';
  const schedBtn = document.createElement('button');
  schedBtn.type = 'button';
  schedBtn.className = 'ghost-btn compact-btn';
  schedBtn.textContent = `+ Schedule Note for ${iso}`;
  schedBtn.addEventListener('click', () => scheduleNoteForDay(iso));
  actions.appendChild(schedBtn);

  const feed = document.getElementById('journalDayFeed');
  feed.innerHTML = '';

  if (!items.length) {
    feed.innerHTML = `<div class="muted">No notes on this date. Pick a highlighted day on the calendar, or schedule one for <strong>${escapeHtml(iso)}</strong>.</div>`;
    return;
  }

  for (const { entry, msg } of items) {
    const card = document.createElement('button');
    card.type = 'button';
    card.className = `insp-item ${isUpcoming(msg) ? 'is-queued' : ''}`;
    card.innerHTML = `
      <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;">
        <strong>${escapeHtml(entry.icon)} ${escapeHtml(entry.title)}</strong>
        <span class="sub">${isUpcoming(msg) ? '⏳ ' + escapeHtml(formatCountdown(msg.scheduled_for)) : escapeHtml(formatRelativeTime(effectiveAt(msg)))} · ${escapeHtml(msg.kind)}</span>
      </div>
      <div dir="auto" style="color:var(--fg-soft);">${escapeHtml((msg.body || msg.media_name || 'Media note').slice(0, 220))}</div>
    `;
    card.addEventListener('click', () => callbacks.jumpToTopic(entry.slug, msg.id));
    feed.appendChild(card);
  }
}

function renderUpcomingQueue(upcoming, todayKey) {
  const box = document.getElementById('upcomingQueue');
  box.innerHTML = '';

  const all = [];
  for (const [day, items] of upcoming) {
    for (const it of items) all.push({ ...it, day });
  }
  all.sort((a, b) => effectiveAt(a.msg).localeCompare(effectiveAt(b.msg)));

  if (!all.length) {
    box.innerHTML =
      '<div class="muted">Nothing queued. Press 🕒 beside <strong>Send</strong> (or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Enter</kbd>) to schedule a note for later.</div>';
    return;
  }

  const tomorrowKey = localDayKey(new Date(Date.now() + 86400e3));
  const sat = new Date();
  sat.setDate(sat.getDate() + ((6 - sat.getDay() + 7) % 7));
  sat.setHours(23, 59, 59, 999);
  const weekEndKey = localDayKey(sat);

  const groups = [
    { label: '📅 Today (Later)', items: [] },
    { label: '🌅 Tomorrow', items: [] },
    { label: '📆 This Week', items: [] },
    { label: '🗓️ Later', items: [] },
  ];
  for (const it of all) {
    if (it.day === todayKey) groups[0].items.push(it);
    else if (it.day === tomorrowKey) groups[1].items.push(it);
    else if (it.day <= weekEndKey) groups[2].items.push(it);
    else groups[3].items.push(it);
  }

  for (const g of groups) {
    if (!g.items.length) continue;
    const head = document.createElement('div');
    head.className = 'date-divider';
    head.innerHTML = `<span>${escapeHtml(g.label)} · ${g.items.length}</span>`;
    box.appendChild(head);
    for (const it of g.items) box.appendChild(buildUpcomingCard(it.entry, it.msg, it.day));
  }
}

function buildUpcomingCard(entry, msg, day) {
  const card = document.createElement('div');
  card.className = 'insp-item upcoming-item';
  const hasMedia = Boolean(msg.media_url || (msg.attachments || []).length);
  card.innerHTML = `
    <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;">
      <strong>${escapeHtml(entry.icon)} ${escapeHtml(entry.title)}</strong>
      <span class="sub">⏳ ${escapeHtml(formatLocalTime(msg.scheduled_for))} · ${escapeHtml(formatCountdown(msg.scheduled_for))}</span>
    </div>
    <div class="sub">${escapeHtml(formatDateHeading(day))}${hasMedia ? ' · 📎 media' : ''}</div>
    <div dir="auto" style="color:var(--fg-soft);">${escapeHtml((msg.body || msg.media_name || 'Media note').slice(0, 200))}</div>
    <div class="row-gap">
      <button type="button" class="tiny-btn q-open">📂 Open in Topic</button>
      <button type="button" class="tiny-btn q-reschedule">🕒 Reschedule</button>
      <button type="button" class="tiny-btn accent-text q-send">⚡ Send Now</button>
    </div>`;
  card.querySelector('.q-open').addEventListener('click', () => callbacks.jumpToTopic(entry.slug, msg.id));
  card.querySelector('.q-reschedule').addEventListener('click', () => openScheduleModal({ entry, msg }));
  card.querySelector('.q-send').addEventListener('click', () => sendNowMessage(entry, msg));
  return card;
}

export async function renderJournalView() {
  if (!state.book) return;
  if (!state.journalItems) {
    try {
      const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/journal`);
      state.journalItems = res.items || [];
    } catch {
      state.journalItems = [];
    }
  }
  const { logged, upcoming } = collectJournalBuckets();
  const todayKey = localDayKey(new Date());

  const upcomingTotal = [...upcoming.values()].reduce((n, v) => n + v.length, 0);
  document.getElementById('upcomingCount').textContent = String(upcomingTotal);

  const queueView = state.journalFilter === 'upcoming';
  document.querySelectorAll('#journalFilterBar .seg-btn').forEach((b) => {
    const on = b.dataset.jfilter === state.journalFilter;
    b.classList.toggle('active', on);
    b.setAttribute('aria-selected', String(on));
  });
  document.getElementById('journalDayHeader').hidden = queueView;
  document.getElementById('journalDayActions').hidden = queueView;
  document.getElementById('journalDayFeed').hidden = queueView;
  document.getElementById('upcomingQueue').hidden = !queueView;

  if (queueView) {
    renderUpcomingQueue(upcoming, todayKey);
    return;
  }

  renderCalendarGrid(logged, upcoming, todayKey);
  renderSelectedDay(logged, upcoming);
}

// MEDIA & VOICE VAULT VIEW (SERVER-PAGINATED + CACHED THUMBNAILS + CLICK-TO-MOUNT VIDEO)
export async function renderMediaVault(opts = {}) {
  const grid = document.getElementById('mediaVaultGrid');
  if (!grid || !state.book) return;
  const bookSlug = state.book.meta.slug;
  const filter = state.mediaFilter || 'all';
  const offset = opts.append ? state.mediaVaultState.items.length : 0;

  try {
    const qs = new URLSearchParams({ kind: filter, offset: String(offset), limit: '60' });
    const page = await api(`/api/books/${encodeURIComponent(bookSlug)}/media?${qs}`);
    if (opts.append && state.mediaVaultState.filter === filter) {
      state.mediaVaultState.items = [...state.mediaVaultState.items, ...(page.items || [])];
    } else {
      state.mediaVaultState = { filter, total: page.total || 0, items: page.items || [] };
    }
    state.mediaVaultState.total = page.total || state.mediaVaultState.items.length;
  } catch (err) {
    grid.innerHTML = `<div class="muted">Could not load media vault: ${escapeHtml(err.message)}</div>`;
    return;
  }

  const { items, total } = state.mediaVaultState;
  grid.innerHTML = '';
  if (!items.length) {
    grid.innerHTML = '<div class="muted">No media files in this filter yet. Record voice memos or drag photos into any topic!</div>';
    return;
  }

  const frag = document.createDocumentFragment();
  for (const m of items) {
    const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(m.filename)}`;
    const card = document.createElement('div');
    card.className = 'vault-card';
    let thumb = `<div class="vault-thumb">📎</div>`;
    if (m.kind === 'image') {
      const thumbSrc = /\.svg$/i.test(m.filename) ? src : `${src}?thumb=1&w=480`;
      thumb = `<div class="vault-thumb"><img src="${thumbSrc}" alt="${escapeHtml(m.filename)}" loading="lazy" decoding="async" /></div>`;
    } else if (m.kind === 'audio') {
      thumb = `<div class="vault-thumb" style="flex-direction:column;padding:0.6rem;gap:0.4rem;"><span>🎙️</span><audio controls preload="none" src="${src}" style="width:100%;height:32px;"></audio></div>`;
    } else if (m.kind === 'video') {
      thumb = `<div class="vault-thumb vault-video-slot" style="position:relative;cursor:pointer;background:#090d16;">
        <img src="${src}?thumb=1&w=480" alt="${escapeHtml(m.filename)}" loading="lazy" decoding="async" style="width:100%;height:100%;object-fit:cover;opacity:0.85;" />
        <span style="position:absolute;inset:0;display:flex;align-items:center;justify-content:center;font-size:1.75rem;color:#fff;text-shadow:0 2px 8px #000;">▶</span>
      </div>`;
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
    const vidSlot = card.querySelector('.vault-video-slot');
    if (vidSlot) {
      const pImg = vidSlot.querySelector('img');
      if (pImg) pImg.addEventListener('error', () => pImg.remove());
      vidSlot.addEventListener('click', () => {
        vidSlot.innerHTML = `<video controls autoplay playsinline src="${src}" style="width:100%;height:100%;"></video>`;
      });
    } else {
      const img = card.querySelector('img');
      if (img) img.addEventListener('click', () => openLightbox(src));
    }
    frag.appendChild(card);
  }

  if (total > items.length) {
    const moreWrap = document.createElement('div');
    moreWrap.style.cssText = 'grid-column:1 / -1;display:flex;justify-content:center;padding:0.75rem 0;';
    const moreBtn = document.createElement('button');
    moreBtn.type = 'button';
    moreBtn.className = 'ghost-btn';
    moreBtn.textContent = `Load more media (${total - items.length} remaining)`;
    moreBtn.addEventListener('click', () => renderMediaVault({ append: true }));
    moreWrap.appendChild(moreBtn);
    frag.appendChild(moreWrap);
  }
  grid.appendChild(frag);
}

function applyViewerMetadata(res) {
  state.viewerManifest = res.manifest;
  const sizeLabel = res.size_bytes >= 1024 * 1024
    ? `${(res.size_bytes / (1024 * 1024)).toFixed(1)} MB`
    : `${(res.size_bytes / 1024).toFixed(1)} KB`;
  document.getElementById('viewerHashInfo').textContent = res.sha256
    ? `${sizeLabel} · sha256:${res.sha256.slice(0, 12)}`
    : `${sizeLabel} · cached .oru`;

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

// BUILT-IN .ORU VIEWER — opens an already-compiled .oru instantaneously; only rebuilds on demand.
export async function loadOrCompileViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  if (state.book.has_built_oru) {
    try {
      const info = await api(`/api/viewer/${encodeURIComponent(slug)}/info`);
      applyViewerMetadata(info);
      return;
    } catch {
      // Fall through to build if the cached .oru was removed or corrupted.
    }
  }
  await compileAndLoadViewer();
}

export async function compileAndLoadViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  const hashEl = document.getElementById('viewerHashInfo');
  const btn = document.getElementById('rebuildViewerBtn');
  if (hashEl) hashEl.textContent = 'Compiling .oru archive…';
  if (btn) btn.disabled = true;
  try {
    const res = await api(`/api/books/${encodeURIComponent(slug)}/build-viewer`, { method: 'POST' });
    state.book.has_built_oru = true;
    applyViewerMetadata(res);
  } catch (err) {
    if (hashEl) hashEl.textContent = `Build failed: ${err.message}`;
    showToast(`Compile failed: ${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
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

  // The pairing QR is what the *other* install scans to reach this one.
  const qrBox = document.getElementById('syncQrBox');
  const qrImg = document.getElementById('syncQrImg');
  const pairCode = document.getElementById('syncPairUrl');
  if (st.enabled && st.pair_url) {
    qrBox.hidden = false;
    pairCode.textContent = st.pair_url;
    // The token changes on every re-enable, so bust the cache deliberately.
    qrImg.src = '/api/sync/pair-qr?t=' + encodeURIComponent(st.pair_url);
  } else {
    qrBox.hidden = true;
    qrImg.removeAttribute('src');
  }
}

// ── DEVICE SYNC (LAN) ─────────────────────────────────────────────────────────
const SYNC_PEER_KEY = 'oru-studio-sync-peer';
let lastSyncPlan = null;

function syncPeer() {
  const raw = (document.getElementById('syncPeerUrl').value || '').trim();
  if (!raw) throw new Error('Paste the other device’s pairing link first');
  let u;
  try {
    u = new URL(raw);
  } catch {
    throw new Error('That is not a valid pairing URL');
  }
  return { base: u.origin, token: u.searchParams.get('pair') || '' };
}

/** Calls the peer host. The token rides in a header because a SameSite=Lax
 *  cookie is never sent across origins. */
async function peerFetch(path, opts = {}) {
  const { base, token } = syncPeer();
  const res = await fetch(base + path, {
    ...opts,
    credentials: 'omit',
    headers: { ...(opts.headers || {}), 'x-oru-pair': token },
  });
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try {
      const body = await res.json();
      msg = body.error || msg;
    } catch {
      /* not json */
    }
    throw new Error(msg);
  }
  return res;
}

function setSyncProgress(done, total, bytes) {
  document.getElementById('syncProgress').hidden = false;
  document.getElementById('syncProgressFill').style.width =
    `${total ? Math.round((done / total) * 100) : 100}%`;
  document.getElementById('syncProgressText').textContent =
    `${done} / ${total} file${total === 1 ? '' : 's'} · ${formatBytes(bytes)}`;
}

function renderSyncPlan(plan) {
  lastSyncPlan = plan;
  const report = document.getElementById('syncReport');
  const pullBtn = document.getElementById('syncPullBtn');
  const pushBtn = document.getElementById('syncPushBtn');
  report.hidden = false;
  pullBtn.hidden = !plan.pull.length;
  pushBtn.hidden = !plan.push.length;
  pullBtn.textContent = `⬇ Pull ${plan.pull.length} file${plan.pull.length === 1 ? '' : 's'}`;
  pushBtn.textContent = `⬆ Push ${plan.push.length} file${plan.push.length === 1 ? '' : 's'}`;

  const sum = (list) => list.reduce((n, f) => n + (f.size || 0), 0);
  report.innerHTML = `
    <div class="sync-stat"><span>⬇ Waiting to download</span><strong>${plan.pull.length} · ${formatBytes(sum(plan.pull))}</strong></div>
    <div class="sync-stat"><span>⬆ Waiting to upload</span><strong>${plan.push.length} · ${formatBytes(sum(plan.push))}</strong></div>
    <div class="sync-stat"><span>✅ Already identical</span><strong>${plan.unchanged}</strong></div>
    ${
      plan.conflicts.length
        ? `<div class="sync-conflict">⚠️ <strong>${plan.conflicts.length}</strong> file(s) changed on <em>both</em> sides since the last sync and were left untouched:<br />${plan.conflicts
            .map((p) => escapeHtml(p))
            .join('<br />')}</div>`
        : '<div class="sync-stat"><span>⚠️ Conflicts</span><strong>none</strong></div>'
    }`;
}

async function analyzeSync() {
  const report = document.getElementById('syncReport');
  report.hidden = false;
  report.innerHTML = '<div class="sub">Comparing manifests…</div>';
  try {
    const local = await api('/api/sync/manifest');
    const remote = await (await peerFetch('/api/sync/manifest')).json();
    const plan = await api('/api/sync/plan', {
      method: 'POST',
      body: JSON.stringify({ remote }),
    });
    renderSyncPlan(plan);
  } catch (err) {
    lastSyncPlan = null;
    document.getElementById('syncPullBtn').hidden = true;
    document.getElementById('syncPushBtn').hidden = true;
    report.innerHTML = `<div class="sync-error">Analysis failed: ${escapeHtml(err.message)}</div>`;
  }
}

async function runSync(direction) {
  const plan = lastSyncPlan;
  if (!plan) {
    showToast('Run Analyze first');
    return;
  }
  const files = direction === 'pull' ? plan.pull : plan.push;
  if (!files.length) {
    showToast(`Nothing to ${direction}`);
    return;
  }
  const { base, token } = syncPeer();
  const progress = document.getElementById('syncProgress');
  progress.hidden = false;
  setSyncProgress(0, files.length, 0);

  let bytes = 0;
  try {
    for (let i = 0; i < files.length; i++) {
      const f = files[i];
      const query = `?path=${encodeURIComponent(f.path)}`;
      let buf;
      if (direction === 'pull') {
        buf = await (await peerFetch(`/api/sync/file${query}`)).arrayBuffer();
      } else {
        const res = await fetch(`/api/sync/file${query}`);
        if (!res.ok) throw new Error(`HTTP ${res.status} for ${f.path}`);
        buf = await res.arrayBuffer();
      }
      const payload = JSON.stringify({
        path: f.path,
        sha256: f.sha256,
        bytes_base64: arrayBufferToBase64(buf),
      });
      if (direction === 'pull') {
        await api('/api/sync/apply', { method: 'POST', body: payload });
      } else {
        await peerFetch('/api/sync/apply', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: payload,
        });
      }
      bytes += f.size;
      setSyncProgress(i + 1, files.length, bytes);
    }

    // Both sides remember what is now in step, so the next Analyze is exact.
    const entries = files.map((f) => ({ path: f.path, sha256: f.sha256 }));
    const commitBody = JSON.stringify({ entries });
    await api('/api/sync/commit', { method: 'POST', body: commitBody });
    await peerFetch('/api/sync/commit', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: commitBody,
    });

    showToast(`Synced ${files.length} file${files.length === 1 ? '' : 's'} (${formatBytes(bytes)})`);
    await callbacks.reloadBooks();
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    await analyzeSync();
  } catch (err) {
    document.getElementById('syncProgressText').textContent = `Failed: ${err.message}`;
    showToast(`Sync failed: ${err.message}`);
  }
}

function initDeviceSync() {
  const input = document.getElementById('syncPeerUrl');
  const saved = localStorage.getItem(SYNC_PEER_KEY);
  if (saved) input.value = saved;
  input.addEventListener('change', () => localStorage.setItem(SYNC_PEER_KEY, input.value.trim()));

  document.getElementById('syncAnalyzeBtn').addEventListener('click', analyzeSync);
  document.getElementById('syncPullBtn').addEventListener('click', () => runSync('pull'));
  document.getElementById('syncPushBtn').addEventListener('click', () => runSync('push'));
  document.getElementById('copySyncPairBtn').addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('syncPairUrl').textContent || '');
    showToast('Copied pairing link');
  });
}
