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
  showConfirmDialog,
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
  document.getElementById('viewerQuickPublishBtn')?.addEventListener('click', openQuickPublishModal);
  document.getElementById('quickPublishBtn')?.addEventListener('click', openQuickPublishModal);
  document.getElementById('viewerBackToSubsBtn')?.addEventListener('click', () => callbacks.switchMode('received'));
  document.getElementById('viewerCheckUpdateBtn')?.addEventListener('click', async () => {
    if (state.viewerTarget?.kind !== 'received') return;
    await receiveSubscriptionById(state.viewerTarget.id, { reopenInViewer: true });
  });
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

  // window.oru postMessage RPC bridge for Built-in Viewer (supports both authored & received read-only books)
  window.addEventListener('message', async (ev) => {
    const frame = document.getElementById('builtinViewerFrame');
    if (!frame || ev.source !== frame.contentWindow) return;
    const msg = ev.data;
    if (!msg || msg.type !== 'oru:rpc' || typeof msg.id !== 'string') return;
    const kvScope = state.viewerTarget?.kind === 'received'
      ? `received-${state.viewerTarget.id}`
      : state.book?.meta?.slug;
    if (!kvScope) return;
    const reply = (p) => frame.contentWindow?.postMessage({ type: 'oru:rpc-result', id: msg.id, ...p }, '*');
    try {
      let result = null;
      if (msg.method === 'getState') {
        const d = await api(`/api/viewer/${encodeURIComponent(kvScope)}/kv/${encodeURIComponent(msg.params?.key || '')}`);
        result = d.value ?? null;
      } else if (msg.method === 'setState') {
        await api(`/api/viewer/${encodeURIComponent(kvScope)}/kv/${encodeURIComponent(msg.params?.key || '')}`, {
          method: 'PUT',
          body: JSON.stringify({ value: msg.params?.value ?? null }),
        });
      } else if (msg.method === 'deleteState') {
        await api(`/api/viewer/${encodeURIComponent(kvScope)}/kv/${encodeURIComponent(msg.params?.key || '')}`, { method: 'DELETE' });
      }
      reply({ result });
    } catch (err) {
      reply({ error: err.message });
    }
  });

  // Quick Publish New Release modal
  document.getElementById('closeQuickPublishBtn')?.addEventListener('click', () => {
    document.getElementById('quickPublishModal')?.close();
  });
  document.getElementById('qpOpenFullPublishBtn')?.addEventListener('click', () => {
    document.getElementById('quickPublishModal')?.close();
    callbacks.switchMode('publish');
  });
  document.getElementById('quickPublishForm')?.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const btn = document.getElementById('qpSubmitBtn');
    const resBox = document.getElementById('qpResultBox');
    btn.disabled = true;
    btn.textContent = 'Publishing…';
    resBox.hidden = false;
    resBox.innerHTML = '<span class="sub">Building read-only .oru release + delta objects…</span>';
    try {
      const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/publish`, {
        method: 'POST',
        body: JSON.stringify({
          mode: 'instant',
          single_html: false,
          sync_remote: document.getElementById('qpSyncRemote').checked,
          bump_edition: true,
          changelog: document.getElementById('qpChangelog').value.trim() || null,
          include_upcoming: document.getElementById('qpIncludeUpcoming').checked,
        }),
      });
      document.getElementById('qpChangelog').value = '';
      await callbacks.reloadCurrentBook({ preserveScroll: true });
      await refreshReleaseInfo();
      const shareUrl = res.feed_url || res.lan_feed_url || res.local_feed_url;
      resBox.innerHTML = `
        <strong>✅ Published Read-Only Release v${escapeHtml(res.edition)}</strong>
        <span class="sub">${escapeHtml(res.sync_status)}</span>
        <div style="display:flex;align-items:center;gap:0.45rem;flex-wrap:wrap;">
          <code dir="ltr" style="flex:1;">${escapeHtml(shareUrl)}</code>
          <button type="button" class="ghost-btn compact-btn qp-copy-url">Copy Link</button>
        </div>`;
      resBox.querySelector('.qp-copy-url')?.addEventListener('click', () => {
        navigator.clipboard?.writeText(shareUrl);
        showToast('Copied read-only release link');
      });
      showToast(`Published release v${res.edition}`);
    } catch (err) {
      resBox.innerHTML = `<span style="color:var(--danger);">Publish failed: ${escapeHtml(err.message)}</span>`;
    } finally {
      btn.disabled = false;
      btn.textContent = '🚀 Publish New Release';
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
        lan_readonly_share: document.getElementById('pubLanReadOnlyShare').checked,
      },
    };
    await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, { method: 'PUT', body: JSON.stringify(meta) });
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    await refreshReleaseInfo();
    document.getElementById('publishLog').textContent = '✓ Sync settings saved.';
    showToast('Sync settings saved');
  });

  document.getElementById('publishRunForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const log = document.getElementById('publishLog');
    const submitBtn = document.getElementById('publishReleaseSubmitBtn');
    if (submitBtn) submitBtn.disabled = true;
    log.textContent = 'Building compiled read-only .oru + delta objects + subscription feed...';
    try {
      const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/publish`, {
        method: 'POST',
        body: JSON.stringify({
          mode: document.getElementById('pubMode').value,
          single_html: document.getElementById('pubSingleHtml').checked,
          sync_remote: document.getElementById('pubSyncRemote').checked,
          bump_edition: true,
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
      await refreshReleaseInfo();
      showToast(`Published read-only release v${res.edition}`);
    } catch (err) {
      log.textContent = `Publish failed: ${err.message}`;
    } finally {
      if (submitBtn) submitBtn.disabled = false;
    }
  });

  document.getElementById('copySubLinkBtn').addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('subLinkCode').textContent || '');
    showToast('Copied subscription link');
  });

  // Read-Only LAN Release Share controls (independent of write-access Mobile Companion)
  document.getElementById('enableReadOnlyLanBtn')?.addEventListener('click', async () => {
    try {
      const st = await api('/api/lan/readonly/enable', { method: 'POST' });
      renderLanStatus(st);
      await refreshReleaseInfo();
      showToast('LAN Read-Only Release Link enabled (source stays private)');
    } catch (err) {
      showToast(err.message);
    }
  });
  document.getElementById('disableReadOnlyLanBtn')?.addEventListener('click', async () => {
    try {
      const st = await api('/api/lan/readonly/disable', { method: 'POST' });
      renderLanStatus(st);
      await refreshReleaseInfo();
      showToast('Stopped LAN Read-Only Release Share');
    } catch (err) {
      showToast(err.message);
    }
  });

  // Received Books & Subscriptions controls
  initSubscriptionsView();

  // Mobile LAN controls
  document.getElementById('enableLanBtn').addEventListener('click', async () => {
    try {
      renderLanStatus(await api('/api/lan/enable', { method: 'POST' }));
      await refreshReleaseInfo();
    } catch (err) { showToast(err.message); }
  });
  document.getElementById('disableLanBtn').addEventListener('click', async () => {
    try {
      renderLanStatus(await api('/api/lan/disable', { method: 'POST' }));
      await refreshReleaseInfo();
    } catch (err) { showToast(err.message); }
  });
  document.getElementById('copyLanUrlBtn').addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('lanPairUrl').textContent || '');
    showToast('Copied Mobile LAN pairing URL');
  });

  initDeviceSync();
  initAstroAdminModal();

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

function setViewerToolbarMode(isReadOnly, sub = null) {
  const backBtn = document.getElementById('viewerBackToSubsBtn');
  const roBadge = document.getElementById('viewerReadOnlyBadge');
  const updBtn = document.getElementById('viewerCheckUpdateBtn');
  const rebuildBtn = document.getElementById('rebuildViewerBtn');
  const quickPubBtn = document.getElementById('viewerQuickPublishBtn');

  if (backBtn) backBtn.hidden = !isReadOnly;
  if (roBadge) {
    roBadge.hidden = !isReadOnly;
    roBadge.textContent = sub
      ? `🔒 Read-Only · ${sub.title}${sub.installed_edition ? ` v${sub.installed_edition}` : ''}`
      : '🔒 Read-Only Export';
  }
  if (updBtn) {
    updBtn.hidden = !isReadOnly;
    updBtn.textContent = sub?.has_update && sub?.available_edition
      ? `⬇ Update to v${sub.available_edition}`
      : '⬇ Check & Update';
  }
  if (rebuildBtn) rebuildBtn.hidden = isReadOnly;
  if (quickPubBtn) quickPubBtn.hidden = isReadOnly;

  renderViewerBottomBar(isReadOnly, sub);
}

/** Telegram-style bottom ownership bar: clearly signals Read-Only .oru vs. Editable Astro Source. */
function renderViewerBottomBar(isReadOnly, sub = null) {
  const bar = document.getElementById('viewerBottomBar');
  const info = document.getElementById('viewerBottomInfo');
  const actions = document.getElementById('viewerBottomActions');
  if (!bar || !info || !actions) return;

  bar.classList.toggle('is-readonly', Boolean(isReadOnly));
  bar.classList.toggle('is-editable', !isReadOnly);

  if (isReadOnly) {
    const ed = sub?.installed_edition ? `v${escapeHtml(sub.installed_edition)}` : '';
    const srcTag = sub ? `<span class="source-pill">${sourceBadgeLabel(sub.source_kind)}</span>` : '';
    const updPill = sub?.has_update && sub?.available_edition
      ? `<span class="update-pill">✨ v${escapeHtml(sub.available_edition)} ready</span>`
      : '';
    info.innerHTML = `
      <span class="ro-pill">🔒 Read-Only .oru Export</span>
      ${srcTag}
      ${updPill}
      <span class="sub">No Astro source — only the author can edit or send messages${ed ? ` · ${ed}` : ''}.</span>
    `;
    actions.innerHTML = '';
    if (sub) {
      const autoLabel = document.createElement('label');
      autoLabel.className = 'check-row';
      autoLabel.style.fontSize = '0.76rem';
      autoLabel.innerHTML = `<input type="checkbox" ${sub.auto_update ? 'checked' : ''} /><span>Auto-Update</span>`;
      autoLabel.querySelector('input').addEventListener('change', async (ev) => {
        const checked = ev.currentTarget.checked;
        try {
          const updated = await api(`/api/subscriptions/${encodeURIComponent(sub.id)}/settings`, {
            method: 'PUT',
            body: JSON.stringify({ auto_update: checked }),
          });
          await refreshSubscriptions({ silent: true });
          renderViewerBottomBar(true, updated);
          showToast(checked ? `Auto-Update enabled for "${sub.title}"` : `Manual Receive mode for "${sub.title}"`);
        } catch (err) {
          ev.currentTarget.checked = !checked;
          showToast(err.message);
        }
      });
      actions.appendChild(autoLabel);

      const recBtn = document.createElement('button');
      recBtn.type = 'button';
      recBtn.className = `${sub.has_update ? 'primary-btn' : 'ghost-btn'} compact-btn`;
      recBtn.textContent = sub.has_update && sub.available_edition
        ? `⬇ Receive v${sub.available_edition}`
        : '⬇ Check & Receive Update';
      recBtn.addEventListener('click', async () => {
        recBtn.disabled = true;
        try {
          await receiveSubscriptionById(sub.id, { reopenInViewer: true });
        } finally {
          recBtn.disabled = false;
        }
      });
      actions.appendChild(recBtn);

      if (sub.site_kind === 'astro_site' || sub.site_kind === 'astro_local' || sub.astro_project_path || sub.admin_panel_url) {
        const manageBtn = document.createElement('button');
        manageBtn.type = 'button';
        manageBtn.className = 'ghost-btn compact-btn';
        manageBtn.textContent = '✍️ Manage / New Post';
        manageBtn.addEventListener('click', () => openAstroAdminModal(sub.id));
        actions.appendChild(manageBtn);
      }
    }
  } else {
    const title = state.book?.meta?.title ? ` · ${escapeHtml(state.book.meta.title)}` : '';
    const hasSource = state.book?.has_astro_source !== false;
    info.innerHTML = hasSource
      ? `<span class="author-source-pill">✍️ Author · Astro Source</span>
         <span class="sub">Editable Astro source is present on this device${title} — you have full write &amp; publish permission.</span>`
      : `<span class="ro-pill">🔒 Read-Only</span>
         <span class="sub">No local Astro source found for this archive.</span>`;
    actions.innerHTML = '';
    if (hasSource) {
      const writeBtn = document.createElement('button');
      writeBtn.type = 'button';
      writeBtn.className = 'primary-btn compact-btn';
      writeBtn.textContent = '💬 Write / Edit Notes';
      writeBtn.addEventListener('click', () => {
        callbacks.switchMode('notebook');
        setTimeout(() => document.getElementById('composerInput')?.focus(), 60);
      });
      actions.appendChild(writeBtn);

      const pubBtn = document.createElement('button');
      pubBtn.type = 'button';
      pubBtn.className = 'ghost-btn compact-btn';
      pubBtn.textContent = '🚀 Publish Release';
      pubBtn.addEventListener('click', openQuickPublishModal);
      actions.appendChild(pubBtn);
    }
  }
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
  state.viewerTarget = { kind: 'authored', slug };
  setViewerToolbarMode(false, null);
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

export async function openReceivedBookInViewer(subId) {
  state.viewerTarget = { kind: 'received', id: subId };
  callbacks.switchMode('viewer', { preserveViewerTarget: true });
  const hashEl = document.getElementById('viewerHashInfo');
  if (hashEl) hashEl.textContent = 'Opening read-only .oru…';
  try {
    const info = await api(`/api/received-viewer/${encodeURIComponent(subId)}/info`);
    setViewerToolbarMode(true, info.subscription || null);
    applyViewerMetadata(info);
  } catch (err) {
    if (hashEl) hashEl.textContent = err.message;
    showToast(`Could not open book: ${err.message}`);
  }
}

export async function compileAndLoadViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  state.viewerTarget = { kind: 'authored', slug };
  setViewerToolbarMode(false, null);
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
  const clean = String(archivePath || '').replace(/^\/+/, '');
  const frame = document.getElementById('builtinViewerFrame');
  if (state.viewerTarget?.kind === 'received') {
    frame.src = `/received-viewer/${encodeURIComponent(state.viewerTarget.id)}/${clean}`;
    return;
  }
  if (!state.book) return;
  frame.src = `/viewer/${encodeURIComponent(state.book.meta.slug)}/${clean}`;
}

export function openQuickPublishModal() {
  if (!state.book) {
    showToast('Open an authored book first to publish a release.');
    return;
  }
  const m = state.book.meta;
  const dlg = document.getElementById('quickPublishModal');
  document.getElementById('qpBookSummary').textContent =
    `Book: "${m.title}" · Current edition: v${m.edition}${m.publish?.auto_bump_edition !== false ? ' (will auto-bump patch version)' : ''}`;
  const resBox = document.getElementById('qpResultBox');
  resBox.hidden = true;
  resBox.innerHTML = '';
  dlg.showModal();
  document.getElementById('qpChangelog')?.focus();
}

export function populateForms() {
  if (!state.book) return;
  const m = state.book.meta;
  document.getElementById('bookTitleLabel').textContent = m.title;
  document.getElementById('bookMetaSub').textContent = `v${m.edition} · ${state.book.entries.length} topics`;
  const srcBadge = document.getElementById('bookSourceBadge');
  if (srcBadge) {
    const hasAstro = state.book.has_astro_source !== false;
    srcBadge.className = hasAstro ? 'author-source-pill' : 'ro-pill';
    srcBadge.textContent = hasAstro ? '✍️ Astro' : '🔒 Read-Only';
    srcBadge.title = hasAstro
      ? 'Editable Astro source present on this device (write & publish enabled)'
      : 'Read-only compiled .oru (no Astro source)';
  }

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
  const lanRoChk = document.getElementById('pubLanReadOnlyShare');
  if (lanRoChk) lanRoChk.checked = p.lan_readonly_share !== false;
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

export async function refreshReleaseInfo() {
  if (!state.book) return;
  const banner = document.getElementById('releaseStatusBanner');
  const panel = document.getElementById('releaseLinksPanel');
  const rows = document.getElementById('releaseLinksRows');
  if (!banner || !panel || !rows) return;
  try {
    const info = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/release-info`);
    state.releaseInfo = info;
    if (info.has_release && info.published_edition) {
      banner.innerHTML = `
        <div>
          <strong>✅ Latest Read-Only Release: v${escapeHtml(info.published_edition)}</strong>
          <div class="sub">${info.size_bytes ? formatBytes(info.size_bytes) : ''}${info.sha256 ? ` · sha256:${escapeHtml(info.sha256.slice(0, 12))}` : ''}${info.has_delta_sync ? ' · Delta Sync Ready' : ''}</div>
          ${info.changelog ? `<div class="sub">Notes: ${escapeHtml(info.changelog)}</div>` : ''}
        </div>
        <span class="sub">Working source: v${escapeHtml(info.current_edition)}</span>
      `;
    } else {
      banner.innerHTML = `
        <div>
          <strong>No release published yet</strong>
          <div class="sub">Click <strong>🚀 Publish New Release</strong> to compile a read-only <code>.oru</code> + delta feed for subscribers.</div>
        </div>
        <span class="sub">Working source: v${escapeHtml(info.current_edition)}</span>
      `;
    }

    const linkItems = [];
    if (info.network_feed_url) {
      linkItems.push({ label: '🌐 Network Subscription Feed (HTTPS)', value: info.network_feed_url });
    }
    if (info.lan_feed_url) {
      linkItems.push({ label: '📡 LAN Read-Only Release Link (No Pairing Needed — Zero Source Access)', value: info.lan_feed_url });
    }
    if (info.local_folder_path) {
      linkItems.push({ label: '📁 Local Synced Folder (Syncthing / Dropbox / Shared Drive)', value: info.local_folder_path });
    }
    if (info.has_release) {
      linkItems.push({ label: '💻 Local Machine Loopback Release Link', value: info.loopback_feed_url });
    }

    if (linkItems.length) {
      panel.hidden = false;
      rows.innerHTML = '';
      for (const item of linkItems) {
        const r = document.createElement('div');
        r.className = 'release-link-row';
        r.innerHTML = `
          <div class="release-link-row-head">
            <strong>${escapeHtml(item.label)}</strong>
            <button type="button" class="ghost-btn compact-btn copy-rel-link">Copy</button>
          </div>
          <code dir="ltr">${escapeHtml(item.value)}</code>
        `;
        r.querySelector('.copy-rel-link').addEventListener('click', () => {
          navigator.clipboard?.writeText(item.value);
          showToast('Copied release link');
        });
        rows.appendChild(r);
      }
    } else {
      panel.hidden = true;
    }
  } catch (err) {
    banner.innerHTML = `<span class="sub">Release status unavailable: ${escapeHtml(err.message)}</span>`;
  }
}

export async function refreshLanStatus() {
  try {
    renderLanStatus(await api('/api/lan/status'));
  } catch (err) {
    document.getElementById('lanStatusText').textContent = err.message;
  }
}

function renderLanStatus(st) {
  const enRoBtn = document.getElementById('enableReadOnlyLanBtn');
  const disRoBtn = document.getElementById('disableReadOnlyLanBtn');
  if (enRoBtn && disRoBtn) {
    enRoBtn.hidden = Boolean(st.readonly_share_enabled);
    disRoBtn.hidden = !st.readonly_share_enabled;
  }

  document.getElementById('lanStatusText').textContent = st.enabled
    ? `LAN Active on port ${st.port} · Paired sessions: ${st.active_sessions}`
    : st.readonly_share_enabled
      ? `Read-Only LAN Release Sharing is active on port ${st.port} (Author editing / Mobile Companion remains locked).`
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

// ── RECEIVED BOOKS & SUBSCRIPTIONS (STRICT READ-ONLY) ────────────────────────

function initSubscriptionsView() {
  const form = document.getElementById('addSubscriptionForm');
  const addAndReceiveBtn = document.getElementById('subAddAndReceiveBtn');
  const checkAllBtn = document.getElementById('checkAllSubsBtn');

  async function submitSubscription(receiveNow) {
    const input = document.getElementById('subSourceInput');
    const autoChk = document.getElementById('subAutoUpdateCheck');
    const statusEl = document.getElementById('subFormStatus');
    const source = (input.value || '').trim();
    if (!source) {
      input.focus();
      return;
    }
    statusEl.textContent = receiveNow ? 'Checking & receiving read-only .oru…' : 'Checking release metadata…';
    try {
      const sub = await api('/api/subscriptions', {
        method: 'POST',
        body: JSON.stringify({
          source,
          auto_update: Boolean(autoChk.checked),
          receive_now: receiveNow,
        }),
      });
      input.value = '';
      autoChk.checked = false;
      statusEl.textContent = receiveNow
        ? `✓ Received "${sub.title}" v${sub.installed_edition || ''}`
        : `✓ Subscribed to "${sub.title}" — click Receive when ready`;
      await refreshSubscriptions();
      showToast(receiveNow ? `Received "${sub.title}"` : `Subscribed to "${sub.title}"`);
    } catch (err) {
      statusEl.textContent = `Error: ${err.message}`;
      showToast(err.message);
    }
  }

  form?.addEventListener('submit', (e) => {
    e.preventDefault();
    submitSubscription(false);
  });
  addAndReceiveBtn?.addEventListener('click', () => submitSubscription(true));
  checkAllBtn?.addEventListener('click', checkAllSubscriptionsNow);
}

export async function refreshSubscriptions({ silent = false } = {}) {
  try {
    state.subscriptions = await api('/api/subscriptions');
    updateReceivedRailBadge();
    renderSubscriptions();
  } catch (err) {
    if (!silent) showToast(`Could not load subscriptions: ${err.message}`);
  }
}

export async function checkAllSubscriptionsNow() {
  const btn = document.getElementById('checkAllSubsBtn');
  if (btn) btn.disabled = true;
  try {
    state.subscriptions = await api('/api/subscriptions/check-all', { method: 'POST' });
    updateReceivedRailBadge();
    renderSubscriptions();
    const updates = state.subscriptions.filter((s) => s.has_update).length;
    showToast(updates ? `${updates} book update(s) available — click Receive Update` : 'All subscribed books are up to date');
  } catch (err) {
    showToast(`Check failed: ${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function receiveSubscriptionById(id, { reopenInViewer = false } = {}) {
  showToast('Receiving read-only update…');
  try {
    const rep = await api(`/api/subscriptions/${encodeURIComponent(id)}/receive`, { method: 'POST' });
    await refreshSubscriptions({ silent: true });
    showToast(rep.message || 'Received latest release');
    if (reopenInViewer) {
      await openReceivedBookInViewer(id);
    }
  } catch (err) {
    showToast(`Receive failed: ${err.message}`);
  }
}

function updateReceivedRailBadge() {
  const dot = document.getElementById('receivedUpdateDot');
  if (!dot) return;
  const hasAnyUpdate = (state.subscriptions || []).some((s) => s.has_update);
  dot.hidden = !hasAnyUpdate;
}

function sourceBadgeLabel(kind) {
  if (kind === 'lan') return '📡 LAN';
  if (kind === 'local') return '📁 Local';
  return '🌐 Network';
}

function renderSubscriptions() {
  const list = document.getElementById('subscriptionsList');
  const countLabel = document.getElementById('subsCountLabel');
  if (!list) return;

  const subs = state.subscriptions || [];
  const updatesCount = subs.filter((s) => s.has_update).length;
  if (countLabel) {
    countLabel.textContent = subs.length
      ? `${subs.length} subscribed book${subs.length === 1 ? '' : 's'} · ${updatesCount} update${updatesCount === 1 ? '' : 's'} waiting · Explicit manual update by default`
      : 'No subscribed books yet. Paste any Network, LAN, or Local release link above.';
  }

  list.innerHTML = '';
  if (!subs.length) {
    list.innerHTML =
      '<div class="muted" style="padding:0.5rem 0;">Books you receive here are strictly <strong>read-only compiled .oru exports</strong> — you will never overwrite the author’s source, and updates only download when you click <strong>Receive / Update</strong> (unless you turn on Auto-Update for a specific book).</div>';
    return;
  }

  for (const sub of subs) {
    const isInstalled = Boolean(sub.installed_edition);
    const card = document.createElement('div');
    card.className = `sub-card ${sub.has_update ? 'has-update' : ''}`;

    const versionLine = isInstalled
      ? `Installed: v${escapeHtml(sub.installed_edition)} (${formatBytes(sub.installed_size_bytes)})`
      : 'Not downloaded yet — click Receive to download';

    const updatePill = sub.has_update
      ? `<span class="update-pill">✨ ${isInstalled ? `Update v${escapeHtml(sub.available_edition || 'new')} available` : `Ready to receive${sub.available_edition ? ` v${escapeHtml(sub.available_edition)}` : ''}`}</span>`
      : '<span class="sub">✅ Up to date</span>';

    const isAstro = sub.site_kind === 'astro_site' || sub.site_kind === 'astro_local';
    const astroPill = sub.site_kind === 'astro_local'
      ? '<span class="astro-site-pill">🚀 Local Astro</span>'
      : sub.site_kind === 'astro_site'
        ? '<span class="astro-site-pill">🚀 Astro Website</span>'
        : '';

    card.innerHTML = `
      <div class="sub-card-head">
        <div>
          <div style="display:flex;align-items:center;gap:0.45rem;flex-wrap:wrap;">
            <strong>${escapeHtml(sub.title || 'Subscribed Book')}</strong>
            ${astroPill || '<span class="ro-pill">🔒 Read-Only</span>'}
            <span class="source-pill">${sourceBadgeLabel(sub.source_kind)}</span>
            ${updatePill}
          </div>
          <div class="sub" style="margin-block-start:0.2rem;">
            ${sub.author ? `By ${escapeHtml(sub.author)} · ` : ''}${versionLine}
          </div>
        </div>
        <button type="button" class="tiny-btn danger sub-del-btn" title="Unsubscribe &amp; remove local .oru">🗑</button>
      </div>
      ${sub.available_changelog ? `<div class="sub">${escapeHtml(sub.available_changelog)}</div>` : ''}
      ${sub.last_sync_summary ? `<div class="sub">${escapeHtml(sub.last_sync_summary)}</div>` : ''}
      ${sub.last_error ? `<div class="sync-error">${escapeHtml(sub.last_error)}</div>` : ''}
      <div class="sub-card-source" dir="ltr">${escapeHtml(sub.source)}</div>
      <div class="sub-card-actions">
        <div class="row-gap" style="flex-wrap:wrap;">
          ${isInstalled ? '<button type="button" class="primary-btn compact-btn sub-read-btn">📖 Read Offline</button>' : ''}
          <button type="button" class="${sub.has_update || !isInstalled ? 'primary-btn' : 'ghost-btn'} compact-btn sub-receive-btn">
            ${!isInstalled ? '⬇ Receive Book' : sub.has_update ? `⬇ Receive Update${sub.available_edition ? ` (v${escapeHtml(sub.available_edition)})` : ''}` : '⬇ Re-check & Update'}
          </button>
          <button type="button" class="ghost-btn compact-btn sub-check-btn">🔍 Check</button>
          ${isAstro ? '<button type="button" class="ghost-btn compact-btn sub-astro-manage-btn">✍️ Manage / New Post</button>' : ''}
          ${sub.admin_panel_url ? `<a class="ghost-btn compact-btn" href="${escapeHtml(sub.admin_panel_url)}" target="_blank" rel="noopener noreferrer">🎛 Admin Panel</a>` : ''}
          ${sub.site_url ? `<a class="ghost-btn compact-btn" href="${escapeHtml(sub.site_url)}" target="_blank" rel="noopener noreferrer">🌐 Live Site</a>` : ''}
        </div>
        <label class="check-row" style="font-size:0.78rem;">
          <input type="checkbox" class="sub-auto-toggle" ${sub.auto_update ? 'checked' : ''} />
          <span>Auto-Update</span>
        </label>
      </div>
    `;

    card.querySelector('.sub-read-btn')?.addEventListener('click', () => openReceivedBookInViewer(sub.id));
    card.querySelector('.sub-astro-manage-btn')?.addEventListener('click', () => openAstroAdminModal(sub.id));
    card.querySelector('.sub-receive-btn')?.addEventListener('click', async (ev) => {
      const btn = ev.currentTarget;
      btn.disabled = true;
      try {
        await receiveSubscriptionById(sub.id);
      } finally {
        btn.disabled = false;
      }
    });
    card.querySelector('.sub-check-btn')?.addEventListener('click', async (ev) => {
      const btn = ev.currentTarget;
      btn.disabled = true;
      try {
        const updated = await api(`/api/subscriptions/${encodeURIComponent(sub.id)}/check`, { method: 'POST' });
        await refreshSubscriptions({ silent: true });
        showToast(
          updated.has_update
            ? `Update available for "${updated.title}" (v${updated.available_edition || 'new'})`
            : `"${updated.title}" is up to date`
        );
      } catch (err) {
        showToast(`Check failed: ${err.message}`);
      } finally {
        btn.disabled = false;
      }
    });
    card.querySelector('.sub-auto-toggle')?.addEventListener('change', async (ev) => {
      const checked = ev.currentTarget.checked;
      try {
        await api(`/api/subscriptions/${encodeURIComponent(sub.id)}/settings`, {
          method: 'PUT',
          body: JSON.stringify({ auto_update: checked }),
        });
        await refreshSubscriptions({ silent: true });
        showToast(
          checked
            ? `Auto-Update enabled for "${sub.title}"`
            : `Switched "${sub.title}" back to manual Receive`
        );
      } catch (err) {
        ev.currentTarget.checked = !checked;
        showToast(err.message);
      }
    });
    card.querySelector('.sub-del-btn')?.addEventListener('click', async () => {
      const ok = await showConfirmDialog(
        'Unsubscribe from Book?',
        `Remove "${sub.title}" and delete its local read-only .oru file? You can re-subscribe anytime.`,
        'Unsubscribe',
        true
      );
      if (!ok) return;
      await api(`/api/subscriptions/${encodeURIComponent(sub.id)}`, { method: 'DELETE' });
      await refreshSubscriptions({ silent: true });
      showToast(`Unsubscribed from "${sub.title}"`);
    });

    list.appendChild(card);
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

// ── LIGHTWEIGHT ASTRO SITE MANAGER MODAL ────────────────────────────────────

let activeAstroSubId = null;
let editingAstroPath = null;

function switchAstroTab(tab) {
  document.querySelectorAll('[data-astro-tab]').forEach((b) => {
    b.classList.toggle('active', b.dataset.astroTab === tab);
  });
  document.getElementById('astroComposeForm').hidden = tab !== 'compose';
  document.getElementById('astroItemsPane').hidden = tab !== 'items';
  document.getElementById('astroLinkForm').hidden = tab !== 'settings';
}

function syncAstroCollectionFields() {
  const col = document.getElementById('astroCollectionSelect')?.value || 'posts';
  const isThread = col === 'threads';
  const postMeta = document.getElementById('astroPostMetaFields');
  const catWrap = document.getElementById('astroCategoryWrap');
  const titleInput = document.getElementById('astroTitleInput');
  if (postMeta) postMeta.hidden = isThread;
  if (catWrap) catWrap.hidden = isThread;
  if (titleInput) titleInput.required = !isThread;
}

function resetAstroComposeForm() {
  editingAstroPath = null;
  document.getElementById('astroTitleInput').value = '';
  document.getElementById('astroSlugInput').value = '';
  document.getElementById('astroDescInput').value = '';
  document.getElementById('astroCategoryInput').value = '';
  document.getElementById('astroTagsInput').value = '';
  document.getElementById('astroDraftCheck').checked = false;
  document.getElementById('astroBodyInput').value = '';
  document.getElementById('astroEditingBadge').textContent = 'Creating new item';
  document.getElementById('astroSaveContentBtn').textContent = '💾 Save Post';
  syncAstroCollectionFields();
}

async function loadAstroProjectContent(subId) {
  const sub = (state.subscriptions || []).find((s) => s.id === subId);
  const unlinked = document.getElementById('astroUnlinkedNotice');
  const saveBtn = document.getElementById('astroSaveContentBtn');
  const listEl = document.getElementById('astroItemsList');
  const countEl = document.getElementById('astroItemsCount');

  if (!sub?.astro_project_path) {
    if (unlinked) unlinked.hidden = false;
    if (saveBtn) saveBtn.disabled = true;
    if (countEl) countEl.textContent = 'No local Astro project linked yet.';
    if (listEl) {
      listEl.innerHTML =
        '<div class="muted" style="padding:0.6rem;">Open the <strong>⚙ Project &amp; Admin Link</strong> tab to link your local Astro folder (e.g. <code>/home/seyal/Social/seyalcraft-fa</code>).</div>';
    }
    return;
  }

  if (unlinked) unlinked.hidden = true;
  if (saveBtn) saveBtn.disabled = false;
  if (countEl) countEl.textContent = 'Loading posts & threads…';

  try {
    const overview = await api(`/api/subscriptions/${encodeURIComponent(subId)}/astro-content`);
    const colSel = document.getElementById('astroCollectionSelect');
    const prevCol = colSel.value;
    colSel.innerHTML = overview.collections
      .map((c) => `<option value="${escapeHtml(c)}">${c === 'threads' ? '🧵 Threads' : `📝 ${escapeHtml(c)}`}</option>`)
      .join('');
    if (overview.collections.includes(prevCol)) colSel.value = prevCol;
    syncAstroCollectionFields();

    const dl = document.getElementById('astroCategoryList');
    if (dl) {
      dl.innerHTML = (overview.categories || [])
        .map((c) => `<option value="${escapeHtml(c)}"></option>`)
        .join('');
    }

    const items = overview.items || [];
    countEl.textContent = `${items.length} item${items.length === 1 ? '' : 's'} in ${overview.project_path}`;
    listEl.innerHTML = '';
    if (!items.length) {
      listEl.innerHTML = '<div class="muted" style="padding:0.6rem;">No posts or threads found yet.</div>';
      return;
    }

    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'astro-item-row';
      row.innerHTML = `
        <div class="astro-item-meta">
          <strong dir="auto">${item.collection === 'threads' ? '🧵' : '📝'} ${escapeHtml(item.title)}</strong>
          <div class="sub">${escapeHtml(item.collection)}${item.category ? ` · ${escapeHtml(item.category)}` : ''}${item.draft ? ' · 🟡 Draft' : ''}${item.date ? ` · ${escapeHtml(item.date.slice(0, 10))}` : ''}</div>
        </div>
        <div class="row-gap">
          <button type="button" class="ghost-btn compact-btn astro-edit-item">✎ Edit</button>
          <button type="button" class="tiny-btn danger astro-del-item" title="Delete file">🗑</button>
        </div>
      `;
      row.querySelector('.astro-edit-item').addEventListener('click', async () => {
        try {
          const detail = await api(
            `/api/subscriptions/${encodeURIComponent(subId)}/astro-content/item?path=${encodeURIComponent(item.path)}`
          );
          editingAstroPath = detail.summary.path;
          colSel.value = detail.summary.collection;
          syncAstroCollectionFields();
          document.getElementById('astroTitleInput').value = detail.summary.title || '';
          document.getElementById('astroSlugInput').value = detail.summary.slug || '';
          document.getElementById('astroDescInput').value = detail.summary.description || '';
          document.getElementById('astroCategoryInput').value = detail.summary.category || '';
          document.getElementById('astroTagsInput').value = (detail.summary.tags || []).join(', ');
          document.getElementById('astroDraftCheck').checked = Boolean(detail.summary.draft);
          document.getElementById('astroBodyInput').value = detail.body || '';
          document.getElementById('astroEditingBadge').textContent = `Editing: ${detail.summary.path}`;
          document.getElementById('astroSaveContentBtn').textContent = '💾 Update File';
          switchAstroTab('compose');
        } catch (err) {
          showToast(err.message);
        }
      });
      row.querySelector('.astro-del-item').addEventListener('click', async () => {
        const ok = await showConfirmDialog(
          'Delete Astro Content File?',
          `Delete "${item.path}" from your Astro project?`,
          'Delete',
          true
        );
        if (!ok) return;
        try {
          await api(
            `/api/subscriptions/${encodeURIComponent(subId)}/astro-content/item?path=${encodeURIComponent(item.path)}`,
            { method: 'DELETE' }
          );
          if (editingAstroPath === item.path) resetAstroComposeForm();
          showToast(`Deleted ${item.path}`);
          await loadAstroProjectContent(subId);
          await refreshSubscriptions({ silent: true });
        } catch (err) {
          showToast(err.message);
        }
      });
      listEl.appendChild(row);
    }
  } catch (err) {
    countEl.textContent = `Error: ${err.message}`;
    listEl.innerHTML = `<div class="sync-error">${escapeHtml(err.message)}</div>`;
  }
}

export async function openAstroAdminModal(subId) {
  activeAstroSubId = subId;
  const sub = (state.subscriptions || []).find((s) => s.id === subId);
  if (!sub) return;

  document.getElementById('astroAdminTitle').textContent = `✍️ Manage "${sub.title}"`;
  document.getElementById('astroAdminSub').textContent = sub.astro_project_path
    ? `Linked Astro project: ${sub.astro_project_path}`
    : 'Link a local Astro project folder or remote Admin URL to create & edit posts.';

  document.getElementById('astroProjectPathInput').value = sub.astro_project_path || '';
  document.getElementById('astroAdminUrlInput').value = sub.admin_panel_url || '';
  const openRemote = document.getElementById('astroOpenRemoteAdminLink');
  if (openRemote) {
    openRemote.hidden = !sub.admin_panel_url;
    if (sub.admin_panel_url) openRemote.href = sub.admin_panel_url;
  }

  resetAstroComposeForm();
  switchAstroTab(sub.astro_project_path ? 'compose' : 'settings');
  document.getElementById('astroAdminModal').showModal();
  await loadAstroProjectContent(subId);
}

function initAstroAdminModal() {
  document.getElementById('closeAstroAdminBtn')?.addEventListener('click', () => {
    document.getElementById('astroAdminModal')?.close();
  });
  document.querySelectorAll('[data-astro-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      switchAstroTab(btn.dataset.astroTab);
      if (btn.dataset.astroTab === 'items' && activeAstroSubId) {
        void loadAstroProjectContent(activeAstroSubId);
      }
    });
  });
  document.getElementById('astroCollectionSelect')?.addEventListener('change', syncAstroCollectionFields);
  document.getElementById('astroResetComposeBtn')?.addEventListener('click', resetAstroComposeForm);
  document.getElementById('astroRefreshItemsBtn')?.addEventListener('click', () => {
    if (activeAstroSubId) void loadAstroProjectContent(activeAstroSubId);
  });

  document.getElementById('astroLinkForm')?.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!activeAstroSubId) return;
    const proj = document.getElementById('astroProjectPathInput').value.trim();
    const adminUrl = document.getElementById('astroAdminUrlInput').value.trim();
    try {
      const updated = await api(`/api/subscriptions/${encodeURIComponent(activeAstroSubId)}/astro-link`, {
        method: 'PUT',
        body: JSON.stringify({
          astro_project_path: proj || null,
          admin_panel_url: adminUrl || null,
        }),
      });
      await refreshSubscriptions({ silent: true });
      const openRemote = document.getElementById('astroOpenRemoteAdminLink');
      if (openRemote) {
        openRemote.hidden = !updated.admin_panel_url;
        if (updated.admin_panel_url) openRemote.href = updated.admin_panel_url;
      }
      document.getElementById('astroAdminSub').textContent = updated.astro_project_path
        ? `Linked Astro project: ${updated.astro_project_path}`
        : 'Link saved.';
      showToast('Saved Astro project & admin links');
      if (updated.astro_project_path) {
        await loadAstroProjectContent(activeAstroSubId);
        switchAstroTab('compose');
      }
    } catch (err) {
      showToast(err.message);
    }
  });

  document.getElementById('astroComposeForm')?.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!activeAstroSubId) return;
    const btn = document.getElementById('astroSaveContentBtn');
    const col = document.getElementById('astroCollectionSelect').value || 'posts';
    const tags = document
      .getElementById('astroTagsInput')
      .value.split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    btn.disabled = true;
    try {
      const res = await api(`/api/subscriptions/${encodeURIComponent(activeAstroSubId)}/astro-content`, {
        method: 'POST',
        body: JSON.stringify({
          path: editingAstroPath,
          collection: col,
          title: document.getElementById('astroTitleInput').value.trim(),
          slug: document.getElementById('astroSlugInput').value.trim(),
          description: document.getElementById('astroDescInput').value.trim(),
          category: document.getElementById('astroCategoryInput').value.trim(),
          tags,
          draft: Boolean(document.getElementById('astroDraftCheck').checked),
          body: document.getElementById('astroBodyInput').value,
          refresh_oru: true,
        }),
      });
      showToast(
        res.refreshed_oru
          ? `✅ Saved ${res.item.path} & refreshed offline .oru book!`
          : `✅ Saved ${res.item.path} to your Astro project!`
      );
      resetAstroComposeForm();
      await loadAstroProjectContent(activeAstroSubId);
      await refreshSubscriptions({ silent: true });
      if (res.refreshed_oru && state.viewerTarget?.kind === 'received' && state.viewerTarget.id === activeAstroSubId) {
        await openReceivedBookInViewer(activeAstroSubId);
      }
    } catch (err) {
      showToast(`Save failed: ${err.message}`);
    } finally {
      btn.disabled = false;
    }
  });
}
