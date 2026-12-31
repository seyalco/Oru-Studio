// Secondary Workspaces: Daily Journal Calendar Heatmap, Media Vault, Built-in .oru Book Viewer,
// Publish & Delta Sync, Mobile LAN Companion, and Book/Studio Settings.

import { iconSvg } from './icons.js';
import {
  api,
  arrayBufferToBase64,
  buildMediaContextActions,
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
  shareMediaFile,
  showConfirmDialog,
  showToast,
} from './api.js';
import {
  buildIdentityAvatarHtml,
  openShareQrModal,
  renderSubscriptionPreview,
  wireAvatarFallbacks,
} from './palette.js';
import { renderStagedTimeBanner, sendNowMessage, openScheduleModal } from './stream.js';
import { state } from './state.js';
import {
  getSavedKeys,
  isKeySaved,
  refreshSaved,
  saveFeedQuote,
  toggleSavedBookPage,
  toggleSavedFeedItem,
} from './saved.js';

let callbacks = {};

function updateNetworkProxyBadge(enabled, proxyUrl) {
  const badge = document.getElementById('networkProxyBadge');
  if (!badge) return;
  if (!enabled) {
    badge.textContent = 'Direct';
    badge.className = 'sub-badge';
    badge.title = 'No proxy configured — requests use the normal network path.';
    return;
  }
  const scheme = String(proxyUrl || '').toLowerCase().split('://')[0] || 'proxy';
  const label = scheme.startsWith('socks') ? 'SOCKS Proxy' : 'HTTP Proxy';
  badge.textContent = label;
  badge.className = 'sub-badge proxy-active';
  badge.title = proxyUrl || '';
}

async function loadNetworkSettingsIntoForm() {
  try {
    const cfg = await api('/api/settings/network');
    const en = document.getElementById('networkProxyEnabled');
    const url = document.getElementById('networkProxyUrl');
    if (en) en.checked = Boolean(cfg.enabled);
    if (url) url.value = cfg.proxy_url || '';
    updateNetworkProxyBadge(Boolean(cfg.enabled), cfg.proxy_url || '');
  } catch {
    // Settings card still works with defaults if the endpoint is temporarily unavailable.
  }
}

function initNetworkSettingsControls() {
  const form = document.getElementById('networkSettingsForm');
  if (!form) return;
  const en = document.getElementById('networkProxyEnabled');
  const url = document.getElementById('networkProxyUrl');
  const status = document.getElementById('networkProxyStatus');
  const testBtn = document.getElementById('networkProxyTestBtn');
  const setStatus = (text) => { if (status) status.textContent = text || ''; };

  en?.addEventListener('change', () => {
    updateNetworkProxyBadge(en.checked, url?.value || '');
    setStatus(en.checked ? 'Enter the proxy address, then save.' : 'Direct connection will be used after saving.');
  });
  url?.addEventListener('input', () => {
    if (en?.checked) updateNetworkProxyBadge(true, url.value);
  });
  form.querySelectorAll('[data-proxy-preset]').forEach((btn) => {
    btn.addEventListener('click', () => {
      if (url) url.value = btn.dataset.proxyPreset || '';
      if (en) en.checked = true;
      updateNetworkProxyBadge(true, url?.value || '');
      setStatus('Preset filled — save to apply.');
      url?.focus();
    });
  });
  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const submit = form.querySelector('button[type="submit"]');
    if (submit) submit.disabled = true;
    setStatus('Saving…');
    try {
      const saved = await api('/api/settings/network', {
        method: 'PUT',
        body: JSON.stringify({ enabled: Boolean(en?.checked), proxy_url: (url?.value || '').trim() }),
      });
      if (en) en.checked = Boolean(saved.enabled);
      if (url) url.value = saved.proxy_url || '';
      updateNetworkProxyBadge(Boolean(saved.enabled), saved.proxy_url || '');
      setStatus(saved.enabled ? '✓ Saved — internet requests now use this proxy.' : '✓ Saved — direct connection.');
      showToast(saved.enabled ? 'Proxy settings saved' : 'Proxy disabled — using direct connection');
    } catch (err) {
      setStatus(`⚠️ ${err.message}`);
      showToast(err.message);
    } finally {
      if (submit) submit.disabled = false;
    }
  });
  testBtn?.addEventListener('click', async () => {
    testBtn.disabled = true;
    setStatus('Testing connection…');
    try {
      const res = await api('/api/settings/network/test', {
        method: 'POST',
        body: JSON.stringify({ enabled: Boolean(en?.checked), proxy_url: (url?.value || '').trim() }),
      });
      const via = res.used_proxy ? ` via ${res.used_proxy}` : ' (direct)';
      setStatus(res.ok ? `✓ ${res.message} ${res.latency_ms} ms${via}` : `⚠️ ${res.message}${via}`);
    } catch (err) {
      setStatus(`⚠️ ${err.message}`);
    } finally {
      testBtn.disabled = false;
    }
  });
  void loadNetworkSettingsIntoForm();
}

// ── DATA, MEDIA & CACHE SETTINGS ─────────────────────────────────────────────
let storageOverviewCache = null;
let activeSubStorageId = null;

function parseNullableBytes(value) {
  const v = String(value ?? '').trim();
  if (!v) return null;
  const n = Number(v);
  return Number.isFinite(n) && n > 0 ? n : null;
}

function setSelectFlexible(sel, value) {
  if (!sel) return;
  const want = value == null ? '' : String(value);
  if (![...sel.options].some((o) => o.value === want)) {
    const opt = document.createElement('option');
    opt.value = want;
    opt.textContent = want === '' ? 'Unlimited' : formatBytes(Number(want));
    sel.appendChild(opt);
  }
  sel.value = want;
}

function policyFromForm(prefix) {
  return {
    images: { enabled: Boolean(document.getElementById(`${prefix}ImagesEnabled`)?.checked), max_bytes: parseNullableBytes(document.getElementById(`${prefix}ImagesMax`)?.value) },
    audio: { enabled: Boolean(document.getElementById(`${prefix}AudioEnabled`)?.checked), max_bytes: parseNullableBytes(document.getElementById(`${prefix}AudioMax`)?.value) },
    video: { enabled: Boolean(document.getElementById(`${prefix}VideoEnabled`)?.checked), max_bytes: parseNullableBytes(document.getElementById(`${prefix}VideoMax`)?.value) },
    attachments: { enabled: Boolean(document.getElementById(`${prefix}AttachEnabled`)?.checked), max_bytes: parseNullableBytes(document.getElementById(`${prefix}AttachMax`)?.value) },
  };
}

function fillPolicyForm(prefix, policy) {
  const p = policy || {};
  const set = (id, val, checked) => {
    const el = document.getElementById(id);
    if (!el) return;
    if (checked !== undefined) el.checked = Boolean(checked);
    else setSelectFlexible(el, val);
  };
  set(`${prefix}ImagesEnabled`, null, p.images?.enabled ?? true);
  set(`${prefix}ImagesMax`, p.images?.max_bytes ?? null);
  set(`${prefix}AudioEnabled`, null, p.audio?.enabled ?? true);
  set(`${prefix}AudioMax`, p.audio?.max_bytes ?? null);
  set(`${prefix}VideoEnabled`, null, p.video?.enabled ?? true);
  set(`${prefix}VideoMax`, p.video?.max_bytes ?? null);
  set(`${prefix}AttachEnabled`, null, p.attachments?.enabled ?? false);
  set(`${prefix}AttachMax`, p.attachments?.max_bytes ?? null);
}

function renderStorageBreakdownHtml(breakdown, { compact = false } = {}) {
  if (!breakdown) return '';
  const parts = [
    ['Core text', breakdown.core_bytes || 0, 'core'],
    ['Photos', breakdown.image_bytes || 0, 'img'],
    ['Audio', breakdown.audio_bytes || 0, 'audio'],
    ['Video', breakdown.video_bytes || 0, 'video'],
    ['Files', breakdown.attachment_bytes || 0, 'file'],
  ].filter(([, v]) => compact ? v > 0 : true);
  return `
    <div class="storage-breakdown">
      ${parts.map(([label, val]) => `<span class="storage-chip"><b>${escapeHtml(formatBytes(val))}</b> ${escapeHtml(label)}</span>`).join('')}
      <span class="storage-chip total"><b>${escapeHtml(formatBytes(breakdown.total_bytes || 0))}</b> total</span>
    </div>`;
}

function renderStorageOverview(overview) {
  storageOverviewCache = overview;
  const box = document.getElementById('storageOverviewBox');
  const badge = document.getElementById('storageUsageBadge');
  if (!overview) return;
  const total = overview.totals || {};
  if (badge) {
    const quota = overview.config?.max_total_cache_bytes;
    badge.textContent = `${formatBytes(total.total_bytes || 0)}${quota ? ` / ${formatBytes(quota)}` : ' used'}`;
  }
  if (box) {
    const topSites = [...(overview.subscriptions || [])]
      .sort((a, b) => (b.breakdown?.total_bytes || 0) - (a.breakdown?.total_bytes || 0))
      .slice(0, 4);
    box.innerHTML = `
      ${renderStorageBreakdownHtml(total)}
      <div class="storage-breakdown">
        <span class="storage-chip saved-storage-chip" title="Personal Saved archive is never auto-cleaned and stays safe even if site caches are reset.">🔖 <b>${escapeHtml(formatBytes(overview.saved?.bytes || 0))}</b> Saved (${Number(overview.saved?.item_count || 0)} items · ${Number(overview.saved?.media_count || 0)} media · read-only)</span>
      </div>
      <div class="stack" style="gap:0.35rem;">
        ${topSites.length ? topSites.map((s) => `
          <div class="storage-site-row">
            <span class="storage-site-name" dir="auto">${escapeHtml(s.title || s.id)}</span>
            <span class="sub">${escapeHtml(formatBytes(s.breakdown?.total_bytes || 0))}${s.pinned_offline ? ' · 📌 pinned' : ''}${s.unread_count ? ` · ${s.unread_count} unread` : ''}</span>
          </div>`).join('') : '<div class="sub">No subscriptions yet.</div>'}
      </div>
      ${overview.next_cleanup_at ? `<div class="sub">Next auto-clean: ${escapeHtml(formatLocalDateTime(overview.next_cleanup_at))}</div>` : ''}
      ${overview.config?.last_cleanup_at ? `<div class="sub">Last cleanup: ${escapeHtml(formatRelativeTime(overview.config.last_cleanup_at))}</div>` : ''}
    `;
  }
}

async function loadStorageSettings() {
  try {
    const overview = await api('/api/settings/storage');
    renderStorageOverview(overview);
    const cfg = overview.config || {};
    const syncSel = document.getElementById('storageSyncInterval');
    if (syncSel) syncSel.value = String(cfg.sync_interval_minutes ?? 30);
    setSelectFlexible(document.getElementById('storageKeepTtl'), cfg.keep_media_ttl_secs ?? null);
    setSelectFlexible(document.getElementById('storageTotalQuota'), cfg.max_total_cache_bytes ?? null);
    setSelectFlexible(document.getElementById('storageSiteQuota'), cfg.default_site_cache_bytes ?? null);
    fillPolicyForm('rule', cfg.sync_policy);
    return overview;
  } catch {
    return null;
  }
}

function initStorageSettingsControls() {
  const form = document.getElementById('storageSettingsForm');
  if (!form) return;
  const status = (txt) => { const el = document.getElementById('storageStatus'); if (el) el.textContent = txt || ''; };
  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const submit = form.querySelector('button[type="submit"]');
    if (submit) submit.disabled = true;
    status('Saving…');
    try {
      const ttlRaw = document.getElementById('storageKeepTtl')?.value ?? '';
      const cfg = {
        sync_policy: policyFromForm('rule'),
        sync_interval_minutes: Number(document.getElementById('storageSyncInterval')?.value ?? 30),
        max_total_cache_bytes: parseNullableBytes(document.getElementById('storageTotalQuota')?.value),
        default_site_cache_bytes: parseNullableBytes(document.getElementById('storageSiteQuota')?.value),
        keep_media_ttl_secs: ttlRaw === '' ? null : Number(ttlRaw),
        last_cleanup_at: storageOverviewCache?.config?.last_cleanup_at || null,
      };
      await api('/api/settings/storage', { method: 'PUT', body: JSON.stringify(cfg) });
      await loadStorageSettings();
      status('✓ Saved');
      showToast('Data & storage settings saved');
    } catch (err) {
      status(`⚠️ ${err.message}`);
      showToast(err.message);
    } finally {
      if (submit) submit.disabled = false;
    }
  });
  document.getElementById('storageCleanupBtn')?.addEventListener('click', async (ev) => {
    ev.currentTarget.disabled = true;
    status('Cleaning old media…');
    try {
      const rep = await api('/api/settings/storage/cleanup', { method: 'POST', body: JSON.stringify({}) });
      await loadStorageSettings();
      status(`✓ Removed ${rep.removed_files} file(s), freed ${formatBytes(rep.freed_bytes || 0)}`);
    } catch (err) {
      status(`⚠️ ${err.message}`);
    } finally {
      ev.currentTarget.disabled = false;
    }
  });
  document.getElementById('storageResetBtn')?.addEventListener('click', async () => {
    const ok = await showConfirmDialog('Reset Media Cache?', 'Delete cached Feed media files for all sites? Core text and .oru books stay intact; omitted media can be downloaded again with one click.', 'Reset Media', true);
    if (!ok) return;
    status('Resetting media cache…');
    try {
      const rep = await api('/api/settings/storage/reset', { method: 'POST', body: JSON.stringify({}) });
      await loadStorageSettings();
      status(`✓ Cleared ${rep.removed_files} media file(s), freed ${formatBytes(rep.freed_bytes || 0)}`);
      showToast('Media cache reset');
    } catch (err) {
      status(`⚠️ ${err.message}`);
    }
  });
  void loadStorageSettings();
}

async function openSubStorageModal(subId) {
  const dlg = document.getElementById('subStorageModal');
  if (!dlg) return;
  activeSubStorageId = subId;
  const title = document.getElementById('subStorageTitle');
  const subLine = document.getElementById('subStorageSub');
  const usage = document.getElementById('subStorageUsage');
  const status = (t) => { const el = document.getElementById('subStorageStatus'); if (el) el.textContent = t || ''; };
  status('');
  if (usage) usage.innerHTML = '<span class="sub">Loading site cache usage…</span>';
  if (!dlg.open) dlg.showModal();
  try {
    const data = await api(`/api/subscriptions/${encodeURIComponent(subId)}/storage`);
    const info = data.subscription || {};
    const cfg = data.config || {};
    if (title) title.textContent = `⚙️ Rules — ${info.title || 'Site'}`;
    if (subLine) {
      const quota = info.effective_quota_bytes;
      subLine.textContent = `${formatBytes(info.breakdown?.total_bytes || 0)} used${quota ? ` of ${formatBytes(quota)}` : ' · unlimited'} · ${info.feed_item_count || 0} cached posts`;
    }
    if (usage) usage.innerHTML = renderStorageBreakdownHtml(info.breakdown || {}) +
      `<div class="sub">${escapeHtml(info.site_kind === 'static_zip' ? '📦 Static site' : info.site_kind === 'rss_site' ? '📰 RSS site' : '📖 Oru site')}${info.pinned_offline ? ' · 📌 pinned offline' : ''}</div>`;
    const useGlobal = document.getElementById('subUseGlobalRules');
    const overrideFields = document.getElementById('subOverrideFields');
    const override = info.policy_override;
    if (useGlobal) useGlobal.checked = !override;
    fillPolicyForm('subRule', override || cfg.sync_policy || data.totals && cfg.sync_policy);
    overrideFields?.querySelectorAll('input,select').forEach((el) => { el.disabled = Boolean(useGlobal?.checked); });
    if (overrideFields) overrideFields.style.opacity = useGlobal?.checked ? '0.55' : '1';
    // Rebind persistent listener via property by cloning? simpler store handler via dataset not needed once: add dedicated listener outside init below.
    const quotaSel = document.getElementById('subQuotaSelect');
    if (quotaSel) {
      if (info.max_cache_bytes == null) quotaSel.value = 'default';
      else if (info.max_cache_bytes >= Number.MAX_SAFE_INTEGER || info.max_cache_bytes === 18446744073709551615) quotaSel.value = 'unlimited';
      else setSelectFlexible(quotaSel, info.max_cache_bytes);
    }
    const pin = document.getElementById('subPinnedOffline');
    if (pin) pin.checked = Boolean(info.pinned_offline);
  } catch (err) {
    if (usage) usage.innerHTML = `<div class="sub">⚠️ ${escapeHtml(err.message)}</div>`;
  }
}

function initSubStorageModal() {
  const dlg = document.getElementById('subStorageModal');
  const form = document.getElementById('subStorageForm');
  if (!dlg || !form) return;
  const status = (t) => { const el = document.getElementById('subStorageStatus'); if (el) el.textContent = t || ''; };
  const applyOverrideState = () => {
    const isGlobal = Boolean(document.getElementById('subUseGlobalRules')?.checked);
    document.getElementById('subOverrideFields')?.querySelectorAll('input,select').forEach((el) => { el.disabled = isGlobal; });
    const wrap = document.getElementById('subOverrideFields');
    if (wrap) wrap.style.opacity = isGlobal ? '0.55' : '1';
  };
  document.getElementById('subUseGlobalRules')?.addEventListener('change', applyOverrideState);
  document.getElementById('closeSubStorageBtn')?.addEventListener('click', () => dlg.close());
  document.getElementById('subStorageCancelBtn')?.addEventListener('click', () => dlg.close());
  dlg.addEventListener('close', () => { activeSubStorageId = null; });
  document.getElementById('subStorageCleanupBtn')?.addEventListener('click', async () => {
    if (!activeSubStorageId) return;
    status('Cleaning this site’s media cache…');
    try {
      const rep = await api('/api/settings/storage/reset', { method: 'POST', body: JSON.stringify({ subscription_id: activeSubStorageId }) });
      status(`✓ Removed ${rep.removed_files} file(s), freed ${formatBytes(rep.freed_bytes || 0)}`);
      await openSubStorageModal(activeSubStorageId);
    } catch (err) { status(`⚠️ ${err.message}`); }
  });
  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    if (!activeSubStorageId) return;
    status('Saving…');
    const useGlobal = Boolean(document.getElementById('subUseGlobalRules')?.checked);
    const quotaVal = document.getElementById('subQuotaSelect')?.value || 'default';
    const payload = {
      pinned_offline: Boolean(document.getElementById('subPinnedOffline')?.checked),
      reset_sync_policy: useGlobal,
      use_default_cache_limit: quotaVal === 'default',
      max_cache_bytes_unlimited: quotaVal === 'unlimited',
      ...(quotaVal !== 'default' && quotaVal !== 'unlimited' ? { max_cache_bytes: Number(quotaVal) } : {}),
      ...(!useGlobal ? { sync_policy: policyFromForm('subRule') } : {}),
    };
    try {
      await api(`/api/subscriptions/${encodeURIComponent(activeSubStorageId)}/storage`, { method: 'PUT', body: JSON.stringify(payload) });
      status('✓ Saved');
      showToast('Download & cache rules saved');
      await loadStorageSettings();
      dlg.close();
    } catch (err) { status(`⚠️ ${err.message}`); showToast(err.message); }
  });
}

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
  document.getElementById('viewerWriteNowBtn')?.addEventListener('click', () => {
    callbacks.switchMode('notebook');
    setTimeout(() => document.getElementById('composerInput')?.focus(), 60);
  });
  const closeViewerMoreMenu = () => {
    const menu = document.getElementById('viewerMoreMenu');
    const btn = document.getElementById('viewerMoreBtn');
    if (menu) menu.hidden = true;
    if (btn) btn.setAttribute('aria-expanded', 'false');
  };
  const openViewerMoreMenu = () => {
    const menu = document.getElementById('viewerMoreMenu');
    const btn = document.getElementById('viewerMoreBtn');
    if (menu) menu.hidden = false;
    if (btn) btn.setAttribute('aria-expanded', 'true');
  };
  const toggleViewerMoreMenu = (ev) => {
    ev?.stopPropagation?.();
    const menu = document.getElementById('viewerMoreMenu');
    if (!menu) return;
    if (menu.hidden) openViewerMoreMenu(); else closeViewerMoreMenu();
  };
  const runViewerDownloadOrUpdate = async () => {
    if (state.viewerTarget?.kind !== 'received') return;
    const subId = state.viewerTarget.id;
    const sub = activeViewerSub;
    closeViewerMoreMenu();
    if (sub?.has_update || !sub?.installed_edition) {
      await receiveSubscriptionById(subId, { reopenInViewer: true });
    } else {
      const checked = await checkSubscriptionById(subId, { silentUpToDate: false });
      if (checked?.has_update) await receiveSubscriptionById(subId, { reopenInViewer: true });
    }
  };
  const runViewerCheckOnly = async () => {
    if (state.viewerTarget?.kind !== 'received') return;
    closeViewerMoreMenu();
    await checkSubscriptionById(state.viewerTarget.id, { silentUpToDate: false });
  };
  document.getElementById('viewerMoreBtn')?.addEventListener('click', toggleViewerMoreMenu);
  document.addEventListener('click', (ev) => {
    if (ev.target.closest('.viewer-more-wrap')) return;
    closeViewerMoreMenu();
  });
  document.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape') closeViewerMoreMenu();
  });
  document.getElementById('viewerCheckUpdateBtn')?.addEventListener('click', runViewerDownloadOrUpdate);
  document.getElementById('viewerMoreCheckBtn')?.addEventListener('click', runViewerCheckOnly);
  document.getElementById('viewerMoreStorageBtn')?.addEventListener('click', () => {
    closeViewerMoreMenu();
    if (state.viewerTarget?.kind === 'received' && activeViewerSub) void openSubStorageModal(activeViewerSub.id);
  });
  document.getElementById('viewerSavePageBtn')?.addEventListener('click', () => void handleViewerSavePageClick());
  document.getElementById('viewerShareSubBtn')?.addEventListener('click', () => {
    closeViewerMoreMenu();
    if (state.viewerTarget?.kind !== 'received' || !activeViewerSub) return;
    openShareQrModal({ kind: 'received', id: activeViewerSub.id, title: activeViewerSub.title });
  });
  document.getElementById('viewerLiveSiteLink')?.addEventListener('click', closeViewerMoreMenu);
  document.getElementById('viewerAutoUpdateCheck')?.addEventListener('change', async (ev) => {
    if (state.viewerTarget?.kind !== 'received') return;
    const subId = state.viewerTarget.id;
    const checked = ev.currentTarget.checked;
    try {
      const updated = await api(`/api/subscriptions/${encodeURIComponent(subId)}/settings`, {
        method: 'PUT',
        body: JSON.stringify({ auto_update: checked }),
      });
      await refreshSubscriptions({ silent: true });
      setViewerToolbarMode(true, updated);
      showToast(checked ? `Auto-update enabled for ${updated.title}` : `Manual updates set for ${updated.title}`);
    } catch (err) {
      ev.currentTarget.checked = !checked;
      showToast(err.message);
    }
  });
  document.querySelectorAll('#viewerDisplaySwitch [data-vmode]').forEach((btn) => {
    btn.addEventListener('click', () => {
      void setViewerDisplayMode(btn.dataset.vmode);
    });
  });
  document.getElementById('viewerLocaleSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
  document.getElementById('viewerTocSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
  const setViewport = (cls, activeId) => {
    const f = document.getElementById('builtinViewerFrame');
    f.classList.remove('mobile-preview', 'tablet-preview');
    if (cls) f.classList.add(cls);
    ['vpDesktopBtn', 'vpTabletBtn', 'vpMobileBtn'].forEach((id) => {
      document.getElementById(id)?.classList.toggle('active', id === activeId);
    });
  };
  document.getElementById('vpDesktopBtn').addEventListener('click', () => { setViewport(null, 'vpDesktopBtn'); closeViewerMoreMenu(); });
  document.getElementById('vpTabletBtn').addEventListener('click', () => { setViewport('tablet-preview', 'vpTabletBtn'); closeViewerMoreMenu(); });
  document.getElementById('vpMobileBtn').addEventListener('click', () => { setViewport('mobile-preview', 'vpMobileBtn'); closeViewerMoreMenu(); });

  // Always push Studio's active Dark / Warm Paper theme into the embedded .oru book on every navigation!
  document.getElementById('builtinViewerFrame')?.addEventListener('load', () => {
    const vf = document.getElementById('builtinViewerFrame');
    const effectiveTheme = document.documentElement.getAttribute('data-theme') === 'light' ? 'light' : 'dark';
    try {
      vf?.contentDocument?.documentElement?.setAttribute('data-theme', effectiveTheme);
    } catch {}
    vf?.contentWindow?.postMessage({ type: 'oru:theme', theme: effectiveTheme }, '*');
    try {
      if (vf?.contentDocument) window.__oruAttachSwipeGestures?.(vf.contentDocument);
    } catch {}
    try {
      window.__oruSyncViewerTypography?.();
    } catch {}
    updateViewerSavePageButton();
  });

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
  document.getElementById('copyCatalogCardBtn')?.addEventListener('click', () => {
    if (!state.book) return;
    const m = state.book.meta;
    const baseUrl = (document.getElementById('pubBaseUrl')?.value || m.publish?.public_base_url || '').trim().replace(/\/+$/, '');
    const tags = (document.getElementById('pubDiscoveryTags')?.value || '')
      .split(',')
      .map((s) => s.trim().replace(/^#/, ''))
      .filter(Boolean);
    const card = {
      title: m.title,
      url: baseUrl ? `${baseUrl}/oru-feed.json` : 'https://YOUR-SITE/oru-feed.json',
      kind: 'oru',
      author: m.author || undefined,
      description: m.description || undefined,
      language: m.default_locale || 'en',
      dir: m.default_locale === 'fa' || m.default_locale === 'ar' ? 'rtl' : 'ltr',
      tags,
      format: 'book',
    };
    navigator.clipboard?.writeText(JSON.stringify(card, null, 2));
    showToast('📋 Copied catalog entry JSON — paste into any open oru-catalog.json');
  });
  document.getElementById('publishConfigForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book) return;
    const discoveryTags = (document.getElementById('pubDiscoveryTags')?.value || '')
      .split(',')
      .map((s) => s.trim().replace(/^#/, ''))
      .filter(Boolean);
    const recommends = (document.getElementById('pubRecommends')?.value || '')
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean)
      .map((line) => {
        const parts = line.split('|').map((p) => p.trim());
        if (parts.length >= 2 && /^https?:\/\//i.test(parts[1])) {
          return { title: parts[0], url: parts[1], tags: [] };
        }
        if (/^https?:\/\//i.test(line)) {
          return { title: line.replace(/^https?:\/\//i, '').replace(/\/.*$/, ''), url: line, tags: [] };
        }
        return null;
      })
      .filter(Boolean);
    const meta = {
      ...state.book.meta,
      tags: discoveryTags,
      recommends,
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
    document.getElementById('publishLog').textContent = '✓ Sync & discovery settings saved.';
    showToast('Sync & discovery settings saved');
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

  // Settings controls
  document.getElementById('uiLangSelect').addEventListener('change', (e) => callbacks.applyLang(e.target.value));
  initNetworkSettingsControls();
  initStorageSettingsControls();
  initSubStorageModal();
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
    const cssInput = document.getElementById('setCustomCss');
    if (cssInput) {
      await api(`/api/books/${encodeURIComponent(meta.slug)}/custom-css`, {
        method: 'PUT',
        body: JSON.stringify({ css: cssInput.value || '' }),
      });
    }
    document.getElementById('settingsSavedMsg').textContent = '✓ Saved';
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    showToast('Book settings saved');
  });

  document.getElementById('exportBookSourceBtn')?.addEventListener('click', () => {
    if (!state.book?.meta?.slug) return;
    const slug = state.book.meta.slug;
    const a = document.createElement('a');
    a.href = `/api/books/${encodeURIComponent(slug)}/export-source`;
    a.download = `${slug}.oru-source.zip`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    showToast(`Exporting ${slug}.oru-source.zip…`);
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
        <div style="display:flex;justify-content:space-between;align-items:center;gap:0.25rem;">
          <span class="sub">${escapeHtml(m.kind)} · ${formatBytes(m.size_bytes)}</span>
          <div class="row-gap" style="gap:0.25rem;">
            <button type="button" class="tiny-btn vault-share-btn" title="Share to TTS / External App (right-click for more)">📤</button>
            <a href="${src}" download class="tiny-btn" title="Download">⬇</a>
          </div>
        </div>
      </div>
    `;
    card.querySelector('.vault-share-btn')?.addEventListener('click', (ev) => {
      ev.stopPropagation();
      void shareMediaFile(bookSlug, m.filename, m.filename);
    });
    card.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      callbacks.showContextMenu?.(
        ev.clientX,
        ev.clientY,
        buildMediaContextActions(bookSlug, m.filename, m.filename)
      );
    });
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

let activeViewerDisplayMode = 'book'; // 'book' | 'feed'
let activeViewerSub = null;
let activeViewerPath = '';
const subSyncState = new Map(); // id -> { phase: 'checking' | 'downloading', label: string }
const justUpdatedIds = new Set();
let feedViewState = {
  subId: null,
  snap: null,
  query: '',
  filter: 'all', // 'all' | 'post' | 'thread'
  visibleCount: 40,
  articleId: null,
  fontScale: 1,
};
let feedScrollObserver = null;

function savedViewerTabFor(subId) {
  try {
    const v = localStorage.getItem(`oru-viewer-tab:${subId}`);
    return v === 'feed' || v === 'book' ? v : null;
  } catch {
    return null;
  }
}

function persistViewerTabFor(subId, mode) {
  if (!subId) return;
  try {
    localStorage.setItem(`oru-viewer-tab:${subId}`, mode);
  } catch {}
}

function replayCrossfade(el) {
  if (!el) return;
  el.style.animation = 'none';
  void el.offsetWidth;
  el.style.animation = '';
}

async function setViewerDisplayMode(mode, { persist = true } = {}) {
  const wantFeed = mode === 'feed';
  activeViewerDisplayMode = wantFeed ? 'feed' : 'book';
  if (persist && state.viewerTarget?.kind === 'received' && state.viewerTarget.id) {
    persistViewerTabFor(state.viewerTarget.id, activeViewerDisplayMode);
  }

  const frame = document.getElementById('builtinViewerFrame');
  const feedStage = document.getElementById('viewerFeedStage');
  const vpSwitch = document.getElementById('viewerViewportSwitch');
  const tocSel = document.getElementById('viewerTocSelect');
  const locSel = document.getElementById('viewerLocaleSelect');

  document.querySelectorAll('#viewerDisplaySwitch [data-vmode]').forEach((b) => {
    b.classList.toggle('active', b.dataset.vmode === activeViewerDisplayMode);
  });

  if (frame) {
    frame.hidden = wantFeed;
    if (!wantFeed) {
      replayCrossfade(frame);
      try { frame.contentWindow?.scrollTo?.(0, 0); } catch {}
    }
  }
  if (feedStage) {
    feedStage.hidden = !wantFeed;
    if (wantFeed) {
      feedStage.scrollTop = 0;
      replayCrossfade(feedStage);
    }
  }
  updateViewerSavePageButton();
  if (vpSwitch) vpSwitch.hidden = wantFeed;
  if (wantFeed) {
    if (tocSel) tocSel.hidden = true;
    if (locSel) locSel.hidden = true;
    await renderViewerRssFeed();
  } else {
    const tocs = state.viewerManifest?.toc || [];
    const locs = Object.entries(state.viewerManifest?.locales || {});
    if (tocSel) tocSel.hidden = !tocs.length;
    if (locSel) locSel.hidden = locs.length <= 1;
  }
}

function feedDateGroupLabel(iso) {
  if (!iso) return 'Earlier';
  const dayKey = localDayKey(iso);
  if (!dayKey) return 'Earlier';
  const todayKey = localDayKey(new Date());
  const yestKey = localDayKey(new Date(Date.now() - 86400e3));
  if (dayKey === todayKey) return 'Today';
  if (dayKey === yestKey) return 'Yesterday';
  const d = new Date(`${dayKey}T12:00:00`);
  if (Number.isNaN(d.getTime())) return dayKey;
  return d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' });
}

function renderFeedSkeleton(stage) {
  stage.innerHTML = `
    <div class="viewer-feed-inner">
      <div class="feed-hero">
        <div class="feed-hero-identity">
          <div class="sub-avatar lg" style="background:var(--surface-3);">📰</div>
          <div style="flex:1;display:flex;flex-direction:column;gap:0.5rem;">
            <div class="skel-line lg"></div>
            <div class="skel-line md"></div>
            <div class="skel-line sm"></div>
          </div>
        </div>
      </div>
      ${[0, 1, 2, 3].map(() => `
        <div class="feed-skeleton-card">
          <div class="skel-line lg"></div>
          <div class="skel-line md"></div>
          <div class="skel-line sm"></div>
        </div>
      `).join('')}
    </div>
  `;
}

function friendlyFeedErrorMessage(raw) {
  const msg = String(raw || '').trim();
  if (!msg) return 'Could not load the latest feed right now.';
  if (/dns|resolve|connect|network|timed out|timeout|unreachable/i.test(msg)) {
    return 'Could not reach the site right now. Check your connection and try again.';
  }
  if (/http\s+404/i.test(msg)) return 'This site’s feed address was not found (HTTP 404).';
  if (/http\s+5\d\d/i.test(msg)) return 'The site is temporarily unavailable. Try again in a moment.';
  if (/not a valid rss|xml|parse/i.test(msg)) return 'The feed could not be read cleanly. Try refreshing later.';
  return msg.slice(0, 180);
}

function renderFeedItemsList() {
  const listEl = document.getElementById('viewerFeedList');
  if (!listEl || !feedViewState.snap) return;
  if (feedScrollObserver) {
    feedScrollObserver.disconnect();
    feedScrollObserver = null;
  }

  const allItems = feedViewState.snap.items || [];
  const q = feedViewState.query.trim().toLowerCase();
  const filtered = allItems.filter((it) => {
    if (feedViewState.filter === 'post' && it.kind === 'thread') return false;
    if (feedViewState.filter === 'thread' && it.kind !== 'thread') return false;
    if (!q) return true;
    const hay = `${it.title || ''} ${it.summary || ''} ${(it.tags || []).join(' ')}`.toLowerCase();
    return hay.includes(q);
  });

  if (!allItems.length) {
    listEl.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:2rem;">📭</div>
        <strong>No posts yet</strong>
        <span class="sub">New posts will appear here after sync.</span>
      </div>`;
    return;
  }

  if (!filtered.length) {
    listEl.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:1.75rem;">🔍</div>
        <strong>No matching items</strong>
        <span class="sub">Try a different search term or switch back to All.</span>
        <button type="button" class="ghost-btn compact-btn" id="feedClearFilterBtn">Clear filters</button>
      </div>`;
    document.getElementById('feedClearFilterBtn')?.addEventListener('click', () => {
      feedViewState.query = '';
      feedViewState.filter = 'all';
      feedViewState.visibleCount = 40;
      const inp = document.getElementById('viewerFeedSearch');
      if (inp) inp.value = '';
      document.querySelectorAll('#viewerFeedFilters .cat-pill').forEach((p) => {
        p.classList.toggle('active', p.dataset.ffilter === 'all');
      });
      renderFeedItemsList();
    });
    return;
  }

  const slice = filtered.slice(0, feedViewState.visibleCount);
  const groups = [];
  const byLabel = new Map();
  for (const it of slice) {
    const label = feedDateGroupLabel(it.published_at);
    if (!byLabel.has(label)) {
      const g = { label, items: [] };
      byLabel.set(label, g);
      groups.push(g);
    }
    byLabel.get(label).items.push(it);
  }

  listEl.innerHTML = groups
    .map((g) => `
      <section class="feed-date-group">
        <div class="feed-date-header"><span>${escapeHtml(g.label)}</span></div>
        ${g.items
          .map((it) => {
            const kindIcon = it.kind === 'thread' ? '🧵' : '📝';
            const timeLabel = it.published_at ? formatLocalTime(it.published_at) : '';
            const relLabel = it.published_at ? formatRelativeTime(it.published_at) : '';
            const timeTitle = it.published_at ? formatLocalDateTime(it.published_at) : '';
            const tagsHtml = (it.tags || [])
              .slice(0, 6)
              .map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`)
              .join('');
            const saveKey = `feed:${feedViewState.subId}:${it.id || ''}`;
            const isSaved = isKeySaved(saveKey);
            const titleEl = `<button type="button" class="viewer-feed-card-title feed-open-btn" data-feed-open="${escapeHtml(it.id || '')}" dir="auto"><span aria-hidden="true">${kindIcon}</span><span>${escapeHtml(it.title || 'Update')}</span></button>`;
            return `
              <article class="viewer-feed-card" data-feed-card="${escapeHtml(it.id || '')}">
                <div class="viewer-feed-card-top">
                  ${titleEl}
                  <div class="row-gap" style="align-items:center;flex-wrap:wrap;justify-content:flex-end;">
                    ${timeLabel ? `<time class="viewer-feed-time" title="${escapeHtml(timeTitle)}">${escapeHtml(relLabel || timeLabel)}</time>` : ''}
                    <button type="button" class="ghost-btn compact-btn feed-save-btn ${isSaved ? 'is-saved active-pill' : ''}" data-feed-save="${escapeHtml(it.id || '')}" aria-pressed="${isSaved ? 'true' : 'false'}" title="${isSaved ? 'Saved to your personal archive — click to remove' : 'Save to your personal archive'}">${isSaved ? '🔖 Saved' : '🔖'}</button>
                  </div>
                </div>
                ${it.summary ? `<p class="viewer-feed-summary" dir="auto">${escapeHtml(it.summary)}</p>` : ''}
                <div class="viewer-feed-card-foot">
                  <div class="feed-tags">${tagsHtml}</div>
                  <div class="row-gap" style="flex-wrap:wrap;">
                    <button type="button" class="primary-btn compact-btn feed-open-btn" data-feed-open="${escapeHtml(it.id || '')}">📖 Read offline</button>
                    ${it.link ? `<a class="ghost-btn compact-btn" href="${escapeHtml(it.link)}" target="_blank" rel="noopener noreferrer">🌐 Original</a>` : ''}
                  </div>
                </div>
              </article>`;
          })
          .join('')}
      </section>`)
    .join('');

  listEl.querySelectorAll('[data-feed-open]').forEach((btn) => {
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      openFeedArticle(btn.dataset.feedOpen);
    });
  });
  listEl.querySelectorAll('[data-feed-save]').forEach((btn) => {
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      void handleFeedSaveClick(feedViewState.subId, btn.dataset.feedSave, btn);
    });
  });

  if (filtered.length > slice.length) {
    const remaining = filtered.length - slice.length;
    const moreWrap = document.createElement('div');
    moreWrap.className = 'feed-load-more';
    const moreBtn = document.createElement('button');
    moreBtn.type = 'button';
    moreBtn.className = 'ghost-btn compact-btn';
    moreBtn.textContent = `Load more (${remaining} remaining)`;
    const loadMore = () => {
      feedViewState.visibleCount += 40;
      renderFeedItemsList();
    };
    moreBtn.addEventListener('click', loadMore);
    moreWrap.appendChild(moreBtn);
    listEl.appendChild(moreWrap);

    if (typeof IntersectionObserver === 'function') {
      feedScrollObserver = new IntersectionObserver(
        (entries) => {
          if (entries.some((e) => e.isIntersecting)) {
            loadMore();
          }
        },
        { root: document.getElementById('viewerFeedStage'), rootMargin: '200px' }
      );
      feedScrollObserver.observe(moreWrap);
    }
  }
}

function syncFeedSaveButtons(subId, itemId, saved) {
  const key = `feed:${subId}:${itemId}`;
  document.querySelectorAll(`[data-feed-save="${CSS.escape(itemId || '')}"]`).forEach((btn) => {
    btn.classList.toggle('is-saved', Boolean(saved));
    btn.classList.toggle('active-pill', Boolean(saved));
    btn.setAttribute('aria-pressed', saved ? 'true' : 'false');
    btn.textContent = saved ? '🔖 Saved' : '🔖';
    btn.title = saved ? 'Saved to your personal archive — click to remove' : 'Save to your personal archive';
  });
  const articleBtn = document.getElementById('feedArticleSaveBtn');
  if (articleBtn && feedViewState.articleId === itemId) {
    articleBtn.classList.toggle('is-saved', Boolean(saved));
    articleBtn.classList.toggle('active-pill', Boolean(saved));
    articleBtn.setAttribute('aria-pressed', saved ? 'true' : 'false');
    articleBtn.textContent = saved ? '🔖 Saved' : '🔖 Save';
  }
  return key;
}

async function handleFeedSaveClick(subId, itemId, btn) {
  const item = (feedViewState.snap?.items || []).find((i) => i.id === itemId);
  if (!item) return;
  if (btn) btn.disabled = true;
  try {
    const res = await toggleSavedFeedItem(subId, item);
    syncFeedSaveButtons(subId, itemId, Boolean(res.saved));
    if (res.saved) {
      showToast('🔖 Saved to your archive', async () => {
        try {
          const undo = await toggleSavedFeedItem(subId, item);
          syncFeedSaveButtons(subId, itemId, Boolean(undo.saved));
        } catch (err) {
          showToast(err.message);
        }
      });
    } else {
      showToast('Removed from Saved', async () => {
        try {
          await toggleSavedFeedItem(subId, item);
          syncFeedSaveButtons(subId, itemId, true);
        } catch (err) {
          showToast(err.message);
        }
      });
    }
  } catch (err) {
    showToast(`Save failed: ${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

function openFeedArticle(itemId) {
  if (!itemId) return;
  feedViewState.articleId = itemId;
  const stage = document.getElementById('viewerFeedStage');
  if (stage) stage.scrollTop = 0;
  void renderViewerRssFeed();
}

function feedMediaFilenameFromUrl(url) {
  const raw = String(url || '');
  const idx = raw.indexOf('/feed-media/');
  if (idx < 0) return '';
  return raw.slice(idx + '/feed-media/'.length).split(/[?#]/)[0];
}

async function downloadFeedAsset(subId, assetPath, btn, stage) {
  if (btn) { btn.disabled = true; btn.textContent = '⬇ Downloading…'; }
  try {
    const res = await api(`/api/subscriptions/${encodeURIComponent(subId)}/fetch-asset`, {
      method: 'POST',
      body: JSON.stringify({ path: assetPath }),
    });
    showToast(`✅ Downloaded ${formatBytes(res.size_bytes || 0)}`);
    const fresh = await api(`/api/subscriptions/${encodeURIComponent(subId)}/feed`);
    feedViewState.snap = fresh;
    await renderViewerRssFeed();
  } catch (err) {
    showToast(`Download failed: ${err.message}`);
    if (btn) { btn.disabled = false; btn.textContent = '↻ Retry download'; }
  }
}

function decorateOmittedFeedMedia(root, subId, omittedList, stage) {
  const omittedMap = new Map((omittedList || [])
    .filter((o) => String(o.path || '').startsWith('feed-media/'))
    .map((o) => [o.path.slice('feed-media/'.length), o]));
  const makePlaceholder = (om, kindHint) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'feed-media-placeholder';
    const icon = om.category === 'audio' ? '🎙️' : om.category === 'video' ? '🎬' : om.category === 'attachment' ? '📎' : '🖼️';
    const label = om.category === 'audio' ? 'Audio' : om.category === 'video' ? 'Video' : om.category === 'attachment' ? 'Attachment' : 'Image';
    const size = om.size ? ` · ${formatBytes(om.size)}` : '';
    btn.innerHTML = `<span class="feed-placeholder-icon">${icon}</span><span><strong>${escapeHtml(label)}${escapeHtml(size)}</strong><small>Not cached — click to download</small></span>`;
    btn.addEventListener('click', () => void downloadFeedAsset(subId, om.path, btn, stage));
    return btn;
  };
  root.querySelectorAll('img[src*="/feed-media/"]').forEach((img) => {
    const file = feedMediaFilenameFromUrl(img.getAttribute('src'));
    const om = omittedMap.get(file);
    if (!om) return;
    const fig = img.closest('figure');
    const placeholder = makePlaceholder(om, 'image');
    if (fig) fig.replaceWith(placeholder); else img.replaceWith(placeholder);
  });
  root.querySelectorAll('a[href*="/feed-media/"]').forEach((a) => {
    const file = feedMediaFilenameFromUrl(a.getAttribute('href'));
    const om = omittedMap.get(file);
    if (!om) return;
    a.replaceWith(makePlaceholder(om, 'file'));
  });
}

function renderFeedArticleView(stage, subId) {
  const snap = feedViewState.snap;
  const items = snap?.items || [];
  let idx = items.findIndex((it) => it.id === feedViewState.articleId);
  if (idx < 0) {
    feedViewState.articleId = null;
    void renderViewerRssFeed();
    return;
  }
  const item = items[idx];
  const dir = snap.dir === 'rtl' ? 'rtl' : 'ltr';
  const scale = Math.max(0.85, Math.min(1.35, feedViewState.fontScale || 1));
  const timeText = item.published_at ? formatLocalDateTime(item.published_at) : '';
  const relText = item.published_at ? formatRelativeTime(item.published_at) : '';
  const tagsHtml = (item.tags || []).slice(0, 8).map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`).join('');
  const hasContent = Boolean(item.content_html && item.content_html.trim());
  const articleKey = `feed:${subId}:${item.id || ''}`;
  const articleSaved = isKeySaved(articleKey);
  stage.innerHTML = `
    <div class="viewer-feed-inner feed-article-viewer" dir="${dir}">
      <header class="feed-article-toolbar">
        <button type="button" class="ghost-btn compact-btn" id="feedArticleBackBtn">← Feed</button>
        <div class="row-gap feed-article-nav">
          <button type="button" class="ghost-btn compact-btn" id="feedArticlePrevBtn" ${idx >= items.length - 1 ? 'disabled' : ''}>‹ Newer</button>
          <span class="sub">${idx + 1} / ${items.length}</span>
          <button type="button" class="ghost-btn compact-btn" id="feedArticleNextBtn" ${idx <= 0 ? 'disabled' : ''}>Older ›</button>
        </div>
        <div class="row-gap">
          <button type="button" class="ghost-btn compact-btn" id="feedFontSmallerBtn" title="Smaller text">A−</button>
          <button type="button" class="ghost-btn compact-btn" id="feedFontLargerBtn" title="Larger text">A+</button>
        </div>
      </header>
      <article class="feed-article-card">
        <div class="feed-article-meta">
          <span>${item.kind === 'thread' ? '🧵 Thread' : '📝 Article'}</span>
          ${timeText ? `<span>·</span><span title="${escapeHtml(timeText)}">${escapeHtml(relText || timeText)}</span>` : ''}
          <div class="row-gap saved-article-meta-actions" style="margin-inline-start:auto;flex-wrap:wrap;">
            <button type="button" class="ghost-btn compact-btn ${articleSaved ? 'is-saved active-pill' : ''}" id="feedArticleSaveBtn" aria-pressed="${articleSaved ? 'true' : 'false'}">${articleSaved ? '🔖 Saved' : '🔖 Save'}</button>
            <button type="button" class="ghost-btn compact-btn" id="feedArticleQuoteBtn" title="Save highlighted text (or summary + private note) as a quote">✂️ Save quote</button>
          </div>
        </div>
        <h1 dir="auto">${escapeHtml(item.title || 'Update')}</h1>
        ${tagsHtml ? `<div class="feed-tags" style="margin-block-end:0.7rem;">${tagsHtml}</div>` : ''}
        <div class="feed-article-content" id="feedArticleContent" style="font-size:${scale}rem">
          ${hasContent ? item.content_html : `<p dir="auto">${escapeHtml(item.summary || 'No cached content for this update.')}</p>`}
        </div>
        <div class="feed-article-foot">
          ${item.link ? `<a class="ghost-btn compact-btn" href="${escapeHtml(item.link)}" target="_blank" rel="noopener noreferrer">🌐 Open on live site</a>` : ''}
          <span class="sub">💡 Full text is cached offline. Media not yet downloaded appears as a one-click placeholder.</span>
        </div>
      </article>
      <section class="feed-article-extra" id="feedInteractionsMount"></section>
      <section class="feed-private-note">
        <h4 style="margin:0;">📝 My private note</h4>
        <div class="sub">Visible only to you and saved offline on this device. You can also quote this post into your notebook.</div>
        <textarea id="feedPrivateNote" rows="3" maxlength="4000" placeholder="Write a private thought, quote, or summary from this post…"></textarea>
        <div class="row-gap" style="flex-wrap:wrap;align-items:center;">
          <button type="button" class="primary-btn compact-btn" id="feedPrivateNoteSaveBtn">💾 Save private note</button>
          <button type="button" class="ghost-btn compact-btn" id="feedPrivateNoteQuoteBtn" title="Copy a quote with the source link">📋 Copy quote</button>
          <span id="feedPrivateNoteStatus" class="sub"></span>
        </div>
      </section>
    </div>
  `;
  const content = document.getElementById('feedArticleContent');
  decorateOmittedFeedMedia(content, subId, snap.omitted || [], stage);

  document.getElementById('feedArticleBackBtn')?.addEventListener('click', () => {
    feedViewState.articleId = null;
    void renderViewerRssFeed();
  });
  document.getElementById('feedArticlePrevBtn')?.addEventListener('click', () => {
    if (idx < items.length - 1) openFeedArticle(items[idx + 1].id);
  });
  document.getElementById('feedArticleNextBtn')?.addEventListener('click', () => {
    if (idx > 0) openFeedArticle(items[idx - 1].id);
  });
  document.getElementById('feedFontSmallerBtn')?.addEventListener('click', () => {
    feedViewState.fontScale = Math.max(0.85, (feedViewState.fontScale || 1) - 0.1);
    renderFeedArticleView(stage, subId);
  });
  document.getElementById('feedFontLargerBtn')?.addEventListener('click', () => {
    feedViewState.fontScale = Math.min(1.35, (feedViewState.fontScale || 1) + 0.1);
    renderFeedArticleView(stage, subId);
  });

  // Private note load/save
  const noteEl = document.getElementById('feedPrivateNote');
  const noteStatus = (t) => { const el = document.getElementById('feedPrivateNoteStatus'); if (el) el.textContent = t || ''; };
  void (async () => {
    try {
      const res = await api(`/api/subscriptions/${encodeURIComponent(subId)}/feed-note?item_id=${encodeURIComponent(item.id || '')}`);
      if (noteEl) noteEl.value = res.body || '';
    } catch {}
  })();
  document.getElementById('feedPrivateNoteSaveBtn')?.addEventListener('click', async (ev) => {
    ev.currentTarget.disabled = true;
    noteStatus('Saving…');
    try {
      await api(`/api/subscriptions/${encodeURIComponent(subId)}/feed-note`, {
        method: 'PUT',
        body: JSON.stringify({ item_id: item.id || '', body: noteEl?.value || '' }),
      });
      noteStatus('✓ Saved offline');
      showToast('Private note saved');
    } catch (err) { noteStatus(`⚠️ ${err.message}`); }
    finally { ev.currentTarget.disabled = false; }
  });
  document.getElementById('feedPrivateNoteQuoteBtn')?.addEventListener('click', async () => {
    const quote = `> ${item.title || ''}
${noteEl?.value || item.summary || ''}${item.link ? `
— ${item.link}` : ''}`;
    try { await navigator.clipboard.writeText(quote); noteStatus('✓ Quote copied'); }
    catch { noteEl.value = quote; noteStatus('Quote inserted into note'); }
  });

  document.getElementById('feedArticleSaveBtn')?.addEventListener('click', async (ev) => {
    const btn = ev.currentTarget;
    btn.disabled = true;
    try {
      const res = await toggleSavedFeedItem(subId, item);
      syncFeedSaveButtons(subId, item.id, Boolean(res.saved));
      if (res.saved) showToast('🔖 Saved to your archive', async () => {
        try {
          const undo = await toggleSavedFeedItem(subId, item);
          syncFeedSaveButtons(subId, item.id, Boolean(undo.saved));
        } catch (err) { showToast(err.message); }
      });
      else showToast('Removed from Saved', async () => {
        try {
          await toggleSavedFeedItem(subId, item);
          syncFeedSaveButtons(subId, item.id, true);
        } catch (err) { showToast(err.message); }
      });
    } catch (err) {
      showToast(`Save failed: ${err.message}`);
    } finally {
      btn.disabled = false;
    }
  });
  const quoteBtn = document.getElementById('feedArticleQuoteBtn');
  quoteBtn?.addEventListener('mousedown', (ev) => ev.preventDefault());
  quoteBtn?.addEventListener('click', async () => {
    let selected = '';
    try {
      const sel = window.getSelection();
      if (sel && sel.rangeCount && content?.contains(sel.anchorNode)) {
        selected = sel.toString().trim();
      }
    } catch {}
    const privateNote = (noteEl?.value || '').trim();
    const fallback = [item.summary, privateNote].map((t) => String(t || '').trim()).filter(Boolean).join('\n\n');
    const quoteText = selected || fallback || item.title || 'Saved quote';
    quoteBtn.disabled = true;
    try {
      await saveFeedQuote(subId, item, quoteText, privateNote);
      showToast(selected ? '✂️ Quote saved to your archive' : '✂️ Summary & note saved as a quote');
    } catch (err) {
      showToast(`Save quote failed: ${err.message}`);
    } finally {
      quoteBtn.disabled = false;
    }
  });

  const interMount = document.getElementById('feedInteractionsMount');
  if (interMount) {
    if (snap.interactions && snap.interactions.supports_comments && item.thread_id) {
      void mountFeedInteractions(interMount, subId, item, stage);
    } else if (item.link) {
      const web = snap.interactions?.web_comments_url || item.link;
      interMount.innerHTML = `<div class="feed-discuss-row"><a class="ghost-btn compact-btn" href="${escapeHtml(web)}" target="_blank" rel="noopener noreferrer">💬 Discuss on website</a><span class="sub">Private notes work offline for every post.</span></div>`;
    }
  }
}

async function mountFeedInteractions(mountEl, subId, item, stage) {
  const threadId = item.thread_id;
  let stateData = null;
  let session = { authenticated: false };
  let replyTo = null;
  let busy = false;

  const load = async () => {
    try {
      const flush = await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/outbox/flush`, { method: 'POST', body: '{}' }).catch(() => null);
      if (flush && flush.sent) showToast(`✅ Sent ${flush.sent} queued comment${flush.sent === 1 ? '' : 's'}`);
    } catch {}
    try { session = await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/session`); } catch { session = { authenticated: false }; }
    try { stateData = await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/threads/${threadId}`); }
    catch (err) { stateData = null; }
    render();
  };

  const formatCommentTime = (sec) => {
    if (!sec) return '';
    try { return formatRelativeTime(new Date(Number(sec) * 1000).toISOString()); } catch { return ''; }
  };

  const render = () => {
    const s = stateData;
    const loggedIn = Boolean(session?.authenticated || s?.authenticated);
    const liked = Boolean(s?.liked);
    const blocked = Boolean(s?.blocked);
    const cachedNote = s?.offline_cached ? '<span class="offline-chip">📴 cached — offline</span>' : '';
    let comments = [];
    if (s) comments = [...(s.items || []), ...(s.own_items || [])].sort((a, b) => (b.seq || 0) - (a.seq || 0));
    mountEl.innerHTML = `
      <div class="feed-interactions-box">
        <div class="feed-interactions-head">
          <h4 style="margin:0;">💬 Comments &amp; Likes</h4>
          ${cachedNote}
          ${s ? `<span class="sub">${Number(s.likes || 0)} like${Number(s.likes || 0) === 1 ? '' : 's'} · ${Number(s.comments || 0)} comment${Number(s.comments || 0) === 1 ? '' : 's'}</span>` : ''}
        </div>
        ${s ? `
          <div class="feed-react-row">
            <button type="button" class="ghost-btn compact-btn ${liked ? 'is-liked' : ''}" id="feedLikeBtn" ${blocked ? 'disabled' : ''}>${liked ? '❤️ Liked' : '🤍 Like'} <span>${Number(s.likes || 0)}</span></button>
            ${loggedIn ? `<span class="sub">Signed in as <strong dir="ltr">${escapeHtml(session.email || '')}</strong></span><button type="button" class="ghost-btn compact-btn" id="feedLogoutBtn">Sign out</button>` : ''}
          </div>
          ${blocked ? '<div class="sub">Interactions are disabled for this account.</div>' : ''}
          ${!loggedIn ? `
            <details class="feed-login-box" id="feedLoginDetails">
              <summary>✉️ Sign in with email to like &amp; comment</summary>
              <form id="feedEmailForm" class="feed-login-row">
                <input type="email" id="feedEmailInput" dir="ltr" placeholder="you@example.com" required />
                <button type="submit" class="ghost-btn compact-btn">Send code</button>
              </form>
              <form id="feedCodeForm" class="feed-login-row" hidden>
                <input type="text" id="feedCodeInput" dir="ltr" inputmode="numeric" maxlength="6" pattern="[0-9]{6}" placeholder="6-digit code" required />
                <button type="submit" class="primary-btn compact-btn">Verify &amp; sign in</button>
              </form>
              <div class="sub" id="feedLoginStatus"></div>
            </details>` : ''}
          <div class="feed-comments-list" id="feedCommentsList">
            ${comments.length ? comments.map((c) => `
              <article class="feed-comment ${c.status === 'pending' ? 'is-pending' : ''}">
                <div class="feed-comment-head">
                  <strong dir="auto">${escapeHtml(c.display_name || 'Reader')}</strong>
                  <span class="sub">${escapeHtml(formatCommentTime(c.created_at))}</span>
                  ${c.status === 'pending' ? '<span class="edition-chip">pending review</span>' : ''}
                </div>
                ${c.reply_to ? `<blockquote class="feed-comment-reply-ref">↪ Reply to #${escapeHtml(String(c.reply_to))}</blockquote>` : ''}
                <p dir="auto">${escapeHtml(c.body || '')}</p>
                ${loggedIn && c.status === 'approved' && !blocked ? `<button type="button" class="ghost-btn compact-btn feed-reply-btn" data-reply-seq="${escapeHtml(String(c.seq))}" data-reply-name="${escapeHtml(c.display_name || 'Reader')}">↩ Reply</button>` : ''}
              </article>`).join('') : `<div class="sub">No approved comments yet.${s.offline_cached ? ' Cached view shown offline.' : ' Be the first to comment.'}</div>`}
          </div>
          ${loggedIn && !blocked ? `
            <form id="feedCommentForm" class="feed-comment-form">
              ${replyTo ? `<div class="sub" id="feedReplyContext">Replying to comment #${escapeHtml(String(replyTo))} <button type="button" class="ghost-btn compact-btn" id="feedCancelReplyBtn">Cancel</button></div>` : ''}
              <textarea id="feedCommentBody" rows="2" maxlength="2000" placeholder="Write a comment… (will be shown after review)"></textarea>
              <div class="row-gap" style="align-items:center;">
                <button type="submit" class="primary-btn compact-btn">Send comment</button>
                <span class="sub" id="feedCommentStatus"></span>
              </div>
            </form>` : (!blocked && s ? '<div class="sub">Sign in above to comment or like.</div>' : '')}
        ` : '<div class="sub">Comments are unavailable right now and no cached copy exists yet.</div>'}
      </div>
    `;
    if (!s) return;
    const loginStatus = (t) => { const el = document.getElementById('feedLoginStatus'); if (el) el.textContent = t || ''; };
    const emailInput = document.getElementById('feedEmailInput');
    document.getElementById('feedLikeBtn')?.addEventListener('click', async () => {
      if (!loggedIn) {
        const det = document.getElementById('feedLoginDetails'); if (det) det.open = true;
        emailInput?.focus(); return;
      }
      if (busy) return;
      busy = true;
      try {
        const res = await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/threads/${threadId}/like`, {
          method: 'POST', body: JSON.stringify({ liked: !stateData.liked }),
        });
        stateData = { ...stateData, ...res };
        render();
      } catch (err) { showToast(`Like failed: ${err.message}`); }
      finally { busy = false; }
    });
    document.getElementById('feedLogoutBtn')?.addEventListener('click', async () => {
      try { await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/logout`, { method: 'POST', body: '{}' }); } catch {}
      session = { authenticated: false };
      await load();
    });
    document.getElementById('feedEmailForm')?.addEventListener('submit', async (ev) => {
      ev.preventDefault();
      const email = emailInput?.value.trim();
      if (!email) return;
      loginStatus('Sending sign-in code…');
      try {
        await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/email/send-code`, { method: 'POST', body: JSON.stringify({ email }) });
        loginStatus('✓ Code sent — check your email.');
        const cf = document.getElementById('feedCodeForm'); if (cf) cf.hidden = false;
        document.getElementById('feedCodeInput')?.focus();
      } catch (err) { loginStatus(`⚠️ ${err.message}`); }
    });
    document.getElementById('feedCodeForm')?.addEventListener('submit', async (ev) => {
      ev.preventDefault();
      const email = emailInput?.value.trim();
      const code = document.getElementById('feedCodeInput')?.value.trim();
      loginStatus('Verifying…');
      try {
        await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/email/verify-code`, { method: 'POST', body: JSON.stringify({ email, code }) });
        loginStatus('✓ Signed in');
        await load();
      } catch (err) { loginStatus(`⚠️ ${err.message}`); }
    });
    document.querySelectorAll('.feed-reply-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        replyTo = Number(btn.dataset.replySeq) || null;
        render();
        document.getElementById('feedCommentBody')?.focus();
      });
    });
    document.getElementById('feedCancelReplyBtn')?.addEventListener('click', () => { replyTo = null; render(); });
    document.getElementById('feedCommentForm')?.addEventListener('submit', async (ev) => {
      ev.preventDefault();
      const ta = document.getElementById('feedCommentBody');
      const body = ta?.value.trim();
      const status = document.getElementById('feedCommentStatus');
      if (!body) return;
      const setStatus = (t) => { if (status) status.textContent = t; };
      setStatus('Sending…');
      try {
        await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/threads/${threadId}/comments`, {
          method: 'POST', body: JSON.stringify({ body, reply_to: replyTo }),
        });
        ta.value = '';
        setStatus('✓ Submitted for review');
        replyTo = null;
        await load();
      } catch (err) {
        // Offline / network failure: persist in the local outbox for automatic delivery later.
        try {
          await api(`/api/subscriptions/${encodeURIComponent(subId)}/interactions/outbox`, {
            method: 'POST', body: JSON.stringify({ thread_id: threadId, body, reply_to: replyTo }),
          });
          ta.value = '';
          setStatus('🕒 Queued offline — will send when online');
        } catch (e2) { setStatus(`⚠️ ${err.message}`); }
      }
    });
  };

  mountEl.innerHTML = `<div class="feed-interactions-box"><div class="feed-interactions-head"><h4 style="margin:0;">💬 Comments &amp; Likes</h4><span class="sub">Loading comments…</span></div></div>`;
  await load();
}

async function renderViewerRssFeed({ forceRefresh = false } = {}) {
  const stage = document.getElementById('viewerFeedStage');
  if (!stage || state.viewerTarget?.kind !== 'received') return;
  const subId = state.viewerTarget.id;

  const isSameSub = feedViewState.subId === subId && feedViewState.snap && !forceRefresh;
  if (!isSameSub) {
    renderFeedSkeleton(stage);
    await refreshSaved({ silent: true }).catch(() => null);
  }

  try {
    const snap = forceRefresh
      ? await api(`/api/subscriptions/${encodeURIComponent(subId)}/feed/refresh`, { method: 'POST', body: '{}' })
      : isSameSub
        ? feedViewState.snap
        : await api(`/api/subscriptions/${encodeURIComponent(subId)}/feed`);
    if (state.viewerTarget?.kind !== 'received' || state.viewerTarget.id !== subId) return;

    feedViewState = {
      subId,
      snap,
      query: isSameSub ? feedViewState.query : '',
      filter: isSameSub ? feedViewState.filter : 'all',
      visibleCount: isSameSub ? feedViewState.visibleCount : 40,
      articleId: isSameSub ? feedViewState.articleId : null,
      fontScale: isSameSub ? feedViewState.fontScale : 1,
    };
    if (feedViewState.articleId) {
      renderFeedArticleView(stage, subId);
      return;
    }

    const dir = snap.dir === 'rtl' ? 'rtl' : 'ltr';
    const items = snap.items || [];
    const sub = activeViewerSub;
    const isRssOnly = sub?.site_kind === 'rss_site';
    const articlesCount = items.filter((i) => i.kind !== 'thread').length;
    const threadsCount = items.filter((i) => i.kind === 'thread').length;
    const heroTitle = snap.title || sub?.title || 'Feed';
    const heroAuthor = snap.author || sub?.author || '';
    const heroDesc = snap.description || sub?.description || '';
    const heroSiteUrl = snap.site_url || sub?.site_url || '';
    const heroFavicon = snap.favicon_url || sub?.favicon_url || null;
    const heroLang = snap.lang || sub?.language || '';
    const updatedRel = snap.updated_at ? formatRelativeTime(snap.updated_at) : '';

    stage.innerHTML = `
      <div class="viewer-feed-inner" dir="${dir}">
        <header class="feed-hero">
          <div class="feed-hero-top">
            <div class="feed-hero-identity">
              ${buildIdentityAvatarHtml({
                title: heroTitle,
                faviconUrl: heroFavicon,
                siteKind: sub?.site_kind || 'rss_site',
                size: 'lg',
              })}
              <div class="feed-hero-title-wrap">
                <div class="sub-title-row">
                  <h2 dir="auto">${escapeHtml(heroTitle)}</h2>
                  <span class="${isRssOnly ? 'rss-site-pill' : 'sub-badge'}">${isRssOnly ? '📰 RSS feed' : '📖 Oru edition'}</span>
                  ${heroLang ? `<span class="lang-chip">${escapeHtml(heroLang.toUpperCase())} · ${dir.toUpperCase()}</span>` : ''}
                </div>
                ${heroDesc ? `<p class="feed-hero-desc" dir="auto">${escapeHtml(heroDesc)}</p>` : ''}
                <div class="feed-hero-meta">
                  ${heroAuthor ? `<span>✍️ ${escapeHtml(heroAuthor)}</span><span>·</span>` : ''}
                  <span>${items.length} item${items.length === 1 ? '' : 's'}</span>
                  ${updatedRel ? `<span>·</span><span>Updated ${escapeHtml(updatedRel)}</span>` : ''}
                </div>
              </div>
            </div>
            <div class="row-gap" style="flex-wrap:wrap;">
              <button type="button" class="ghost-btn compact-btn" id="viewerFeedRefreshBtn">↻ Refresh</button>
              <button type="button" class="ghost-btn compact-btn" id="viewerFeedToBookBtn">📖 Open book</button>
              ${heroSiteUrl ? `<a class="ghost-btn compact-btn" href="${escapeHtml(heroSiteUrl)}" target="_blank" rel="noopener noreferrer">🌐 Open live site</a>` : ''}
            </div>
          </div>
        </header>

        <div class="feed-toolbar">
          <div class="feed-search-wrap">
            <input id="viewerFeedSearch" type="search" placeholder="Search posts &amp; threads…" value="${escapeHtml(feedViewState.query)}" aria-label="Search within feed" />
          </div>
          <div class="feed-filter-chips" id="viewerFeedFilters" role="group" aria-label="Filter feed items">
            <button type="button" class="cat-pill ${feedViewState.filter === 'all' ? 'active' : ''}" data-ffilter="all">All (${items.length})</button>
            <button type="button" class="cat-pill ${feedViewState.filter === 'post' ? 'active' : ''}" data-ffilter="post">📝 Articles (${articlesCount})</button>
            <button type="button" class="cat-pill ${feedViewState.filter === 'thread' ? 'active' : ''}" data-ffilter="thread">🧵 Threads (${threadsCount})</button>
          </div>
        </div>

        <div id="viewerFeedList" class="viewer-feed-list"></div>
      </div>
    `;

    wireAvatarFallbacks(stage);
    renderFeedItemsList();

    document.getElementById('viewerFeedRefreshBtn')?.addEventListener('click', () => void renderViewerRssFeed({ forceRefresh: true }));
    document.getElementById('viewerFeedToBookBtn')?.addEventListener('click', () => void setViewerDisplayMode('book'));
    document.getElementById('viewerFeedSearch')?.addEventListener('input', (ev) => {
      feedViewState.query = ev.currentTarget.value || '';
      feedViewState.visibleCount = 40;
      renderFeedItemsList();
    });
    document.querySelectorAll('#viewerFeedFilters .cat-pill').forEach((btn) => {
      btn.addEventListener('click', () => {
        feedViewState.filter = btn.dataset.ffilter || 'all';
        feedViewState.visibleCount = 40;
        document.querySelectorAll('#viewerFeedFilters .cat-pill').forEach((x) => {
          x.classList.toggle('active', x === btn);
        });
        renderFeedItemsList();
      });
    });
  } catch (err) {
    stage.innerHTML = `
      <div class="viewer-feed-inner">
        <div class="feed-error-state">
          <div style="font-size:1.85rem;">⚠️</div>
          <strong>Could not load feed</strong>
          <span class="sub">${escapeHtml(friendlyFeedErrorMessage(err.message))}</span>
          <div class="row-gap">
            <button type="button" class="primary-btn compact-btn" id="viewerFeedRetryBtn">↻ Retry</button>
            <button type="button" class="ghost-btn compact-btn" id="viewerFeedFallbackBookBtn">📖 Open Offline Book</button>
          </div>
        </div>
      </div>`;
    document.getElementById('viewerFeedRetryBtn')?.addEventListener('click', () => void renderViewerRssFeed({ forceRefresh: true }));
    document.getElementById('viewerFeedFallbackBookBtn')?.addEventListener('click', () => void setViewerDisplayMode('book'));
  }
}

function buildStatusChipInfo(sub, syncInfo) {
  if (syncInfo) {
    return { cls: 'status-syncing', label: 'Syncing…' };
  }
  if (sub?.last_error) {
    return { cls: 'status-error', label: 'Needs attention' };
  }
  if (!sub?.installed_edition) {
    return { cls: 'status-pending', label: 'Ready to download' };
  }
  if (sub?.has_update) {
    return { cls: 'status-update', label: 'Update available' };
  }
  if (sub?.source_kind === 'upload' || sub?.source_kind === 'site_folder') {
    return { cls: 'status-synced', label: sub.source_kind === 'site_folder' ? 'Editable site' : 'Hosted offline' };
  }
  return { cls: 'status-synced', label: 'Synced' };
}

function setViewerToolbarMode(isReadOnly, sub = null) {
  activeViewerSub = isReadOnly ? sub : null;
  const backBtn = document.getElementById('viewerBackToSubsBtn');
  const titleEl = document.getElementById('viewerBookTitle');
  const roBadge = document.getElementById('viewerReadOnlyBadge');
  const statusChip = document.getElementById('viewerStatusChip');
  const edBadge = document.getElementById('viewerEditableBadge');
  const modeSwitch = document.getElementById('viewerDisplaySwitch');
  const writeBtn = document.getElementById('viewerWriteNowBtn');
  const updBtn = document.getElementById('viewerCheckUpdateBtn');
  const autoWrap = document.getElementById('viewerAutoUpdateWrap');
  const autoChk = document.getElementById('viewerAutoUpdateCheck');
  const shareBtn = document.getElementById('viewerShareSubBtn');
  const dlOruLink = document.getElementById('viewerDownloadOruLink');
  const liveLink = document.getElementById('viewerLiveSiteLink');
  const rebuildBtn = document.getElementById('rebuildViewerBtn');
  const quickPubBtn = document.getElementById('viewerQuickPublishBtn');
  const moreCheckBtn = document.getElementById('viewerMoreCheckBtn');
  const moreStorageBtn = document.getElementById('viewerMoreStorageBtn');
  const menuDivider = document.getElementById('viewerMenuDivider');

  const isUploaded = Boolean(isReadOnly && (sub?.source_kind === 'upload' || sub?.source_kind === 'site_folder'));
  const hasSource = !isReadOnly && state.book?.has_astro_source !== false;
  const hasFeed = Boolean(isReadOnly && sub && (sub.rss_feed_url || sub.site_kind === 'rss_site'));
  const isSyncing = Boolean(sub && subSyncState.has(sub.id));

  if (backBtn) backBtn.hidden = !isReadOnly;
  if (titleEl) {
    titleEl.textContent = isReadOnly
      ? (sub?.title || 'Subscription')
      : (state.book?.meta?.title || 'Book Preview');
  }
  if (roBadge) {
    // In subscription view the status chip below already communicates state;
    // keep the old "Subscription/Offline copy" pill only for authored copies.
    roBadge.hidden = isReadOnly || hasSource;
    roBadge.className = 'sub-badge';
    roBadge.textContent = '📥 Offline copy';
    roBadge.title = 'Offline copy — updates arrive as new editions; subscribers cannot edit the original site.';
  }
  if (statusChip) {
    if (isReadOnly && sub) {
      const st = buildStatusChipInfo(sub, subSyncState.get(sub.id));
      statusChip.hidden = false;
      statusChip.className = `status-chip ${st.cls}`;
      statusChip.innerHTML = `<i class="status-dot"></i>${escapeHtml(st.label)}`;
    } else {
      statusChip.hidden = true;
    }
  }
  if (edBadge) edBadge.hidden = !hasSource;
  if (modeSwitch) modeSwitch.hidden = !hasFeed;

  if (writeBtn) writeBtn.hidden = !hasSource;
  if (rebuildBtn) rebuildBtn.hidden = isReadOnly;
  if (quickPubBtn) quickPubBtn.hidden = !hasSource;
  if (shareBtn) shareBtn.hidden = !(isReadOnly && sub);
  if (dlOruLink) {
    const canExport = Boolean(isReadOnly && sub?.installed_edition);
    dlOruLink.hidden = !canExport;
    if (canExport) dlOruLink.href = `/api/subscriptions/${encodeURIComponent(sub.id)}/download-oru`;
  }
  if (moreCheckBtn) moreCheckBtn.hidden = !isReadOnly || isUploaded;
  if (moreStorageBtn) moreStorageBtn.hidden = !isReadOnly;
  if (menuDivider) menuDivider.hidden = !isReadOnly;

  if (updBtn) {
    const canDownload = Boolean(isReadOnly && sub && !isUploaded && !isSyncing && (sub.has_update || !sub.installed_edition || sub.last_error));
    updBtn.hidden = !canDownload;
    updBtn.disabled = isSyncing;
    const primaryAction = Boolean(sub?.has_update || !sub?.installed_edition);
    updBtn.className = `${primaryAction ? 'primary-btn' : 'ghost-btn'} compact-btn`;
    if (!sub?.installed_edition) {
      updBtn.textContent = '⬇ Download';
      updBtn.title = 'Download the offline edition';
    } else if (sub?.has_update && sub?.available_edition) {
      updBtn.textContent = '⬇ Update';
      updBtn.title = `Download offline edition v${sub.available_edition}`;
    } else {
      updBtn.textContent = '↻ Retry';
      updBtn.title = 'Retry syncing this subscription';
    }
  }
  if (autoWrap && autoChk) {
    autoWrap.hidden = !(isReadOnly && sub) || isUploaded;
    autoChk.checked = Boolean(sub?.auto_update);
  }
  if (liveLink) {
    liveLink.hidden = !(isReadOnly && sub?.site_url);
    if (sub?.site_url) liveLink.href = sub.site_url;
  }

  const moreMenu = document.getElementById('viewerMoreMenu');
  const moreBtn = document.getElementById('viewerMoreBtn');
  if (moreMenu) moreMenu.hidden = true;
  if (moreBtn) moreBtn.setAttribute('aria-expanded', 'false');

  if (!hasFeed && activeViewerDisplayMode === 'feed') {
    void setViewerDisplayMode('book', { persist: false });
  }
}

function applyViewerMetadata(res) {
  state.viewerManifest = res.manifest;
  const sizeLabel = res.size_bytes >= 1024 * 1024
    ? `${(res.size_bytes / (1024 * 1024)).toFixed(1)} MB`
    : `${(res.size_bytes / 1024).toFixed(1)} KB`;
  const metaTip = res.sha256
    ? `v${res.manifest?.edition || ''} · ${sizeLabel} · sha256:${res.sha256.slice(0, 12)}`
    : `v${res.manifest?.edition || ''} · ${sizeLabel}`;
  const titleEl = document.getElementById('viewerBookTitle');
  if (titleEl) {
    if (res.manifest?.title) titleEl.textContent = res.manifest.title;
    titleEl.title = metaTip;
  }
  const roBadge = document.getElementById('viewerReadOnlyBadge');
  if (roBadge && !roBadge.hidden) roBadge.title = metaTip;

  const locSel = document.getElementById('viewerLocaleSelect');
  const locs = Object.entries(res.manifest.locales || {});
  if (locs.length > 1) {
    locSel.hidden = activeViewerDisplayMode === 'feed';
    locSel.innerHTML = locs.map(([c, l]) => `<option value="${escapeHtml(l.entry)}">${escapeHtml(l.label)} (${escapeHtml(c)})</option>`).join('');
  } else {
    locSel.hidden = true;
  }

  const tocSel = document.getElementById('viewerTocSelect');
  const tocs = res.manifest.toc || [];
  if (tocs.length) {
    tocSel.hidden = activeViewerDisplayMode === 'feed';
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
  activeViewerDisplayMode = 'book';
  setViewerToolbarMode(false, null);
  void setViewerDisplayMode('book');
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

export async function openReceivedBookInViewer(subId, initialMode = null, opts = {}) {
  state.viewerTarget = { kind: 'received', id: subId };
  callbacks.switchMode('viewer', { preserveViewerTarget: true });
  try {
    const info = await api(`/api/received-viewer/${encodeURIComponent(subId)}/info`);
    const sub = info.subscription || null;
    const hasFeed = Boolean(sub && (sub.rss_feed_url || sub.site_kind === 'rss_site'));
    const preferred = initialMode || savedViewerTabFor(subId) || (hasFeed ? 'feed' : 'book');
    activeViewerDisplayMode = preferred === 'feed' && hasFeed ? 'feed' : 'book';
    if (opts?.articleId) {
      feedViewState.subId = subId;
      feedViewState.articleId = opts.articleId;
    } else {
      feedViewState.articleId = null;
    }
    setViewerToolbarMode(true, sub);
    applyViewerMetadata(info);
    if (opts?.archivePath && activeViewerDisplayMode === 'book') {
      loadViewerPath(opts.archivePath);
    }
    await setViewerDisplayMode(activeViewerDisplayMode, { persist: Boolean(initialMode) });
    if (activeViewerDisplayMode === 'feed') {
      // Opening the Feed marks all currently cached items as read (Telegram-channel style).
      try {
        await api(`/api/subscriptions/${encodeURIComponent(subId)}/read`, { method: 'POST', body: JSON.stringify({}) });
        const localSub = (state.subscriptions || []).find((s) => s.id === subId);
        if (localSub) localSub.unread_count = 0;
        updateReceivedRailBadge();
        renderSubscriptions();
      } catch {}
    }
  } catch (err) {
    showToast(`Could not open book: ${err.message}`);
  }
}

export async function compileAndLoadViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  state.viewerTarget = { kind: 'authored', slug };
  setViewerToolbarMode(false, null);
  const btn = document.getElementById('rebuildViewerBtn');
  if (btn) btn.disabled = true;
  try {
    const res = await api(`/api/books/${encodeURIComponent(slug)}/build-viewer`, { method: 'POST' });
    state.book.has_built_oru = true;
    applyViewerMetadata(res);
  } catch (err) {
    showToast(`Compile failed: ${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

function currentViewerPageInfo() {
  const frame = document.getElementById('builtinViewerFrame');
  let archivePath = activeViewerPath || '';
  let pageTitle = '';
  try {
    const pathname = frame?.contentWindow?.location?.pathname || '';
    const prefix = state.viewerTarget?.kind === 'received'
      ? `/received-viewer/${encodeURIComponent(state.viewerTarget.id)}/`
      : (state.book?.meta?.slug ? `/viewer/${encodeURIComponent(state.book.meta.slug)}/` : '');
    if (prefix && pathname.startsWith(prefix)) {
      archivePath = decodeURIComponent(pathname.slice(prefix.length)) || archivePath;
    }
    pageTitle = frame?.contentDocument?.title || '';
  } catch {}
  if (archivePath) activeViewerPath = archivePath;
  const tocs = state.viewerManifest?.toc || [];
  const toc = tocs.find((t) => t.path === archivePath);
  const bookTitle = state.viewerManifest?.title || state.book?.meta?.title || activeViewerSub?.title || 'Book';
  if (
    !pageTitle ||
    /Oru Studio/i.test(pageTitle) ||
    (state.viewerManifest?.title && pageTitle.trim() === state.viewerManifest.title.trim())
  ) {
    pageTitle = toc?.title || pageTitle || bookTitle;
  }
  return {
    archivePath,
    pageTitle: pageTitle || 'Book page',
    bookTitle,
  };
}

function archivePathToSiteUrl(siteUrl, archivePath) {
  const base = String(siteUrl || '').replace(/\/+$/, '');
  if (!base) return null;
  let rel = String(archivePath || '').replace(/^\/+/, '').replace(/^site\//, '');
  if (rel === 'index.html') rel = '';
  else if (rel.endsWith('/index.html')) rel = rel.slice(0, -'index.html'.length);
  return `${base}/${rel}`;
}

function viewerBookPagePayload() {
  const page = currentViewerPageInfo();
  const isReceived = state.viewerTarget?.kind === 'received';
  const sub = isReceived ? activeViewerSub : null;
  const subId = isReceived ? state.viewerTarget.id : null;
  const bookSlug = !isReceived ? (state.book?.meta?.slug || null) : null;
  const sourceId = subId || bookSlug || 'book';
  const archivePath = page.archivePath || '';
  const lang = isReceived ? (sub?.language || null) : (state.book?.meta?.default_locale || null);
  const dir = isReceived
    ? (sub?.dir || (lang === 'fa' || lang === 'ar' ? 'rtl' : 'ltr'))
    : (lang === 'fa' || lang === 'ar' ? 'rtl' : 'ltr');
  const siteUrl = isReceived ? (sub?.site_url || null) : null;
  return {
    kind: 'book_page',
    source_key: `book:${sourceId}:${archivePath}`,
    title: page.pageTitle,
    summary: `${page.bookTitle}${archivePath ? ` · ${archivePath}` : ''}`,
    source_site_title: isReceived ? (sub?.title || page.bookTitle) : page.bookTitle,
    source_site_url: siteUrl,
    source_favicon_url: isReceived ? (sub?.favicon_url || null) : null,
    source_sub_id: subId,
    source_archive_path: archivePath || null,
    source_book_slug: bookSlug,
    author: isReceived ? (sub?.author || null) : (state.book?.meta?.author || null),
    lang,
    dir,
    original_url: siteUrl && archivePath ? archivePathToSiteUrl(siteUrl, archivePath) : null,
  };
}

function updateViewerSavePageButton() {
  const btn = document.getElementById('viewerSavePageBtn');
  if (!btn) return;
  const payload = viewerBookPagePayload();
  const saved = isKeySaved(payload.source_key);
  btn.textContent = saved ? '🔖 Saved' : '🔖 Save page';
  btn.classList.toggle('active-pill', saved);
  btn.setAttribute('aria-pressed', saved ? 'true' : 'false');
  btn.disabled = !payload.source_archive_path;
  btn.title = payload.source_archive_path
    ? `Save "${payload.title}" to your personal 🔖 Saved archive`
    : 'Open a book page first';
}

async function handleViewerSavePageClick() {
  const btn = document.getElementById('viewerSavePageBtn');
  const payload = viewerBookPagePayload();
  if (!payload.source_archive_path) {
    showToast('Open a book page first');
    return;
  }
  if (btn) btn.disabled = true;
  try {
    const res = await toggleSavedBookPage(payload);
    updateViewerSavePageButton();
    if (res.saved) showToast(`🔖 Saved "${payload.title}"`);
    else showToast('Removed page from Saved', async () => {
      try {
        await toggleSavedBookPage(payload);
        updateViewerSavePageButton();
      } catch (err) { showToast(err.message); }
    });
  } catch (err) {
    showToast(`Save failed: ${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

function loadViewerPath(archivePath) {
  const clean = String(archivePath || '').replace(/^\/+/, '');
  activeViewerPath = clean;
  const frame = document.getElementById('builtinViewerFrame');
  if (state.viewerTarget?.kind === 'received') {
    frame.src = `/received-viewer/${encodeURIComponent(state.viewerTarget.id)}/${clean}`;
    updateViewerSavePageButton();
    return;
  }
  if (!state.book) return;
  frame.src = `/viewer/${encodeURIComponent(state.book.meta.slug)}/${clean}`;
  updateViewerSavePageButton();
}

export async function openSavedBookPage(item) {
  const archivePath = String(item?.source_archive_path || '').replace(/^\/+/, '');
  try {
    if (item?.source_sub_id) {
      await openReceivedBookInViewer(item.source_sub_id, 'book');
      if (archivePath) {
        await setViewerDisplayMode('book', { persist: false });
        loadViewerPath(archivePath);
      }
      updateViewerSavePageButton();
    } else if (item?.source_book_slug) {
      if (state.book?.meta?.slug !== item.source_book_slug) {
        await callbacks.loadBook(item.source_book_slug);
      }
      await loadOrCompileViewer();
      if (archivePath) loadViewerPath(archivePath);
      updateViewerSavePageButton();
    } else if (item?.original_url) {
      window.open(item.original_url, '_blank', 'noopener');
    }
  } catch (err) {
    showToast(`Could not open saved page: ${err.message}`);
  }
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
    const hasSource = state.book.has_astro_source !== false;
    srcBadge.className = hasSource ? 'author-source-pill' : 'sub-badge';
    srcBadge.textContent = hasSource ? '✍️ Source' : '📥 Offline copy';
    srcBadge.title = hasSource
      ? 'Editable Oru native source on this device (compiles natively on Android & Desktop with zero external tools)'
      : 'Compiled offline edition (read-only — no editable source on this device)';
  }

  document.getElementById('setTitle').value = m.title;
  document.getElementById('setDesc').value = m.description || '';
  document.getElementById('setAuthor').value = m.author || '';
  document.getElementById('setEdition').value = m.edition || '0.1.0';
  document.getElementById('setAccent').value = m.accent_color || '#6366f1';
  document.getElementById('setLocale').value = m.default_locale || 'en';
  document.getElementById('setFolders').value = (m.folders || ['Journal', 'Projects', 'Ideas']).join(', ');
  document.getElementById('setOrigins').value = (m.allowed_origins || []).join(', ');
  const cssField = document.getElementById('setCustomCss');
  if (cssField) {
    cssField.value = '';
    api(`/api/books/${encodeURIComponent(m.slug)}/custom-css`)
      .then((res) => { if (state.book?.meta?.slug === m.slug) cssField.value = res?.css || ''; })
      .catch(() => {});
  }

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
  const discTags = document.getElementById('pubDiscoveryTags');
  if (discTags) discTags.value = (m.tags || []).join(', ');
  const discRecs = document.getElementById('pubRecommends');
  if (discRecs) {
    discRecs.value = (m.recommends || []).map((r) => `${r.title} | ${r.url}`).join('\n');
  }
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

// ── SUBSCRIPTIONS & OFFLINE LIBRARY ──────────────────────────────────────────

let inlinePreviewSeq = 0;
let inlinePreviewTimer = null;
let selectedStaticArchiveFile = null;
let pendingReplaceSubId = null;
let activeSiteBuilderSubId = null;

function setReceivedTopTab(tab) {
  const mode = tab === 'upload' || tab === 'builder' ? tab : 'subscribe';
  const map = [
    ['subscribe', 'receivedTabSubscribe', 'addSubscriptionForm'],
    ['upload', 'receivedTabUpload', 'uploadStaticSiteForm'],
    ['builder', 'receivedTabBuilder', 'createSiteFolderForm'],
  ];
  for (const [key, btnId, formId] of map) {
    const active = mode === key;
    const btn = document.getElementById(btnId);
    const form = document.getElementById(formId);
    if (btn) {
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-selected', String(active));
    }
    if (form) form.hidden = !active;
  }
}

async function openSiteBuilderModal(subId) {
  const dlg = document.getElementById('siteBuilderModal');
  if (!dlg || !subId) return;
  activeSiteBuilderSubId = subId;
  const sub = (state.subscriptions || []).find((s) => s.id === subId);
  const titleEl = document.getElementById('siteBuilderTitle');
  if (titleEl) titleEl.textContent = `📁 ${sub?.title || 'Static Site'} — File Manager`;
  const oruLink = document.getElementById('siteBuilderExportOruLink');
  if (oruLink) oruLink.href = `/api/subscriptions/${encodeURIComponent(subId)}/download-oru`;
  const zipLink = document.getElementById('siteBuilderExportZipLink');
  if (zipLink) zipLink.href = `/api/static-sites/${encodeURIComponent(subId)}/download-zip`;
  const edBox = document.getElementById('siteBuilderEditorBox');
  if (edBox) edBox.hidden = true;
  const st = document.getElementById('siteBuilderStatus');
  if (st) st.textContent = '';
  if (!dlg.open) dlg.showModal();
  await refreshSiteBuilderFiles();
}

async function refreshSiteBuilderFiles() {
  const listEl = document.getElementById('siteBuilderFileList');
  if (!listEl || !activeSiteBuilderSubId) return;
  const subId = activeSiteBuilderSubId;
  listEl.innerHTML = '<div class="sub">Loading site files…</div>';
  try {
    const res = await api(`/api/static-sites/${encodeURIComponent(subId)}/files`);
    const files = res.files || [];
    if (!files.length) {
      listEl.innerHTML = '<div class="sub">No files yet — upload files or click ✨ Paste / New Text File.</div>';
      return;
    }
    listEl.innerHTML = '';
    for (const f of files) {
      const row = document.createElement('div');
      row.className = 'insp-item';
      row.style.cursor = 'default';
      row.innerHTML = `
        <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;flex-wrap:wrap;">
          <div style="min-width:0;flex:1;">
            <strong dir="ltr">${f.is_text ? '📄' : '🖼️'} ${escapeHtml(f.path)}</strong>
            <span class="sub"> · ${formatBytes(f.size_bytes)}</span>
          </div>
          <div class="row-gap" style="gap:0.3rem;">
            ${f.is_text ? '<button type="button" class="ghost-btn compact-btn sb-edit-btn">✎ Edit</button>' : ''}
            <button type="button" class="tiny-btn danger sb-del-btn" title="Delete file">🗑</button>
          </div>
        </div>
      `;
      row.querySelector('.sb-edit-btn')?.addEventListener('click', async () => {
        const st = document.getElementById('siteBuilderStatus');
        if (st) st.textContent = `Loading ${f.path}…`;
        try {
          const data = await api(
            `/api/static-sites/${encodeURIComponent(subId)}/file?path=${encodeURIComponent(f.path)}`
          );
          document.getElementById('siteBuilderEditPath').value = f.path;
          document.getElementById('siteBuilderEditContent').value = data.content || '';
          document.getElementById('siteBuilderEditorBox').hidden = false;
          if (st) st.textContent = '';
          document.getElementById('siteBuilderEditContent')?.focus();
        } catch (err) {
          if (st) st.textContent = `⚠️ ${err.message}`;
        }
      });
      row.querySelector('.sb-del-btn')?.addEventListener('click', async () => {
        const ok = await showConfirmDialog(
          'Delete Site File?',
          `Remove "${f.path}" and repack the offline .oru book?`,
          'Delete',
          true
        );
        if (!ok) return;
        try {
          await api(
            `/api/static-sites/${encodeURIComponent(subId)}/file?path=${encodeURIComponent(f.path)}`,
            { method: 'DELETE' }
          );
          await refreshSiteBuilderFiles();
          await refreshSubscriptions({ silent: true });
          showToast(`Deleted ${f.path} & repacked .oru`);
        } catch (err) {
          showToast(err.message);
        }
      });
      listEl.appendChild(row);
    }
  } catch (err) {
    listEl.innerHTML = `<div class="sub" style="color:var(--danger);">⚠️ ${escapeHtml(err.message)}</div>`;
  }
}

export function openUploadStaticSitePanel() {
  callbacks.switchMode?.('received');
  setReceivedTopTab('upload');
  setTimeout(() => {
    document.getElementById('staticDropZone')?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    document.getElementById('staticDropZone')?.focus();
  }, 50);
}

async function uploadStaticSiteFile(file, opts = {}) {
  const qs = new URLSearchParams();
  qs.set('filename', file.name || 'static-site.zip');
  if (opts.title) qs.set('title', opts.title);
  if (opts.author) qs.set('author', opts.author);
  if (opts.description) qs.set('description', opts.description);
  if (opts.replaceId) qs.set('replace_id', opts.replaceId);

  const res = await fetch(`/api/subscriptions/upload?${qs.toString()}`, {
    method: 'POST',
    headers: { 'content-type': 'application/octet-stream' },
    body: file,
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch {}
  if (!res.ok) {
    throw new Error(data?.error || text || `Upload failed (HTTP ${res.status})`);
  }
  return data;
}

async function fetchInlineSubPreview(rawUrl) {
  const box = document.getElementById('subInlinePreview');
  const trimmed = String(rawUrl || '').trim();
  if (!trimmed) {
    renderSubscriptionPreview(box, null);
    return;
  }
  const seq = ++inlinePreviewSeq;
  renderSubscriptionPreview(box, { loading: true });
  try {
    const data = await api('/api/subscriptions/preview', {
      method: 'POST',
      body: JSON.stringify({ source: trimmed }),
    });
    if (seq !== inlinePreviewSeq) return;
    renderSubscriptionPreview(box, { data });
  } catch (err) {
    if (seq !== inlinePreviewSeq) return;
    renderSubscriptionPreview(box, { error: err.message });
  }
}

function initSubscriptionsView() {
  const form = document.getElementById('addSubscriptionForm');
  const input = document.getElementById('subSourceInput');
  const previewBtn = document.getElementById('subPreviewBtn');
  const addAndReceiveBtn = document.getElementById('subAddAndReceiveBtn');
  const checkAllBtn = document.getElementById('checkAllSubsBtn');

  previewBtn?.addEventListener('click', () => void fetchInlineSubPreview(input?.value || ''));
  input?.addEventListener('paste', () => {
    setTimeout(() => void fetchInlineSubPreview(input.value), 30);
  });
  input?.addEventListener('input', () => {
    if (inlinePreviewTimer) clearTimeout(inlinePreviewTimer);
    const val = input.value.trim();
    if (!val) {
      renderSubscriptionPreview(document.getElementById('subInlinePreview'), null);
      return;
    }
    if (/^(https?:\/\/|oru:\/\/|\/)/i.test(val) && val.length >= 10) {
      inlinePreviewTimer = setTimeout(() => void fetchInlineSubPreview(val), 520);
    }
  });

  async function submitSubscription(receiveNow) {
    const autoChk = document.getElementById('subAutoUpdateCheck');
    const statusEl = document.getElementById('subFormStatus');
    const source = (input.value || '').trim();
    if (!source) {
      input.focus();
      return;
    }
    statusEl.textContent = receiveNow ? 'Subscribing & downloading offline copy…' : 'Checking metadata…';
    if (addAndReceiveBtn) addAndReceiveBtn.disabled = true;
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
      autoChk.checked = true;
      renderSubscriptionPreview(document.getElementById('subInlinePreview'), null);
      if (receiveNow) {
        justUpdatedIds.add(sub.id);
        setTimeout(() => { justUpdatedIds.delete(sub.id); }, 1800);
      }
      statusEl.textContent = receiveNow
        ? `✅ ${sub.title} downloaded (v${sub.installed_edition || 'latest'})`
        : `✅ Subscribed to ${sub.title}`;
      await refreshSubscriptions();
      showToast(
        receiveNow
          ? `✅ ${sub.title} downloaded (v${sub.installed_edition || 'latest'})`
          : `✅ Subscribed to ${sub.title}`
      );
    } catch (err) {
      statusEl.textContent = `Could not add: ${err.message}`;
      showToast(err.message);
    } finally {
      if (addAndReceiveBtn) addAndReceiveBtn.disabled = false;
    }
  }

  form?.addEventListener('submit', (e) => {
    e.preventDefault();
    submitSubscription(false);
  });
  addAndReceiveBtn?.addEventListener('click', () => submitSubscription(true));
  checkAllBtn?.addEventListener('click', checkAllSubscriptionsNow);

  // Top tab switcher: Subscribe by Link vs Upload Static Site (.zip / .oru) vs Build Site (Files / AI)
  document.getElementById('receivedTabSubscribe')?.addEventListener('click', () => setReceivedTopTab('subscribe'));
  document.getElementById('receivedTabUpload')?.addEventListener('click', () => setReceivedTopTab('upload'));
  document.getElementById('receivedTabBuilder')?.addEventListener('click', () => setReceivedTopTab('builder'));

  // Folder-based Static Site Builder (no ZIP / no PC / no Astro required)
  const createSiteForm = document.getElementById('createSiteFolderForm');
  createSiteForm?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const title = document.getElementById('builderSiteTitle')?.value?.trim() || '';
    const language = document.getElementById('builderSiteLang')?.value || 'en';
    const author = document.getElementById('builderSiteAuthor')?.value?.trim() || '';
    const description = document.getElementById('builderSiteDesc')?.value?.trim() || '';
    const starter_html = document.getElementById('builderStarterHtml')?.value || '';
    const st = document.getElementById('createSiteFolderStatus');
    const btn = document.getElementById('createSiteFolderSubmitBtn');
    if (!title) return;
    if (btn) btn.disabled = true;
    if (st) st.textContent = 'Creating site folder & packing .oru…';
    try {
      const sub = await api('/api/static-sites', {
        method: 'POST',
        body: JSON.stringify({
          title,
          language,
          author: author || null,
          description: description || null,
          starter_html: starter_html.trim() ? starter_html : null,
        }),
      });
      createSiteForm.reset();
      await refreshSubscriptions({ silent: true });
      if (st) st.textContent = `✅ Created "${sub.title}"`;
      showToast(`✅ Created "${sub.title}" — add or paste files anytime`);
      await openSiteBuilderModal(sub.id);
    } catch (err) {
      if (st) st.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  document.getElementById('closeSiteBuilderBtn')?.addEventListener('click', () => {
    document.getElementById('siteBuilderModal')?.close();
  });
  document.getElementById('siteBuilderNewFileBtn')?.addEventListener('click', () => {
    document.getElementById('siteBuilderEditPath').value = '';
    document.getElementById('siteBuilderEditContent').value = '';
    document.getElementById('siteBuilderEditorBox').hidden = false;
    document.getElementById('siteBuilderEditPath')?.focus();
  });
  document.getElementById('siteBuilderCancelEditBtn')?.addEventListener('click', () => {
    document.getElementById('siteBuilderEditorBox').hidden = true;
  });
  document.getElementById('siteBuilderSaveTextBtn')?.addEventListener('click', async (ev) => {
    const subId = activeSiteBuilderSubId;
    const relPath = document.getElementById('siteBuilderEditPath')?.value?.trim() || '';
    const content = document.getElementById('siteBuilderEditContent')?.value ?? '';
    const st = document.getElementById('siteBuilderStatus');
    if (!subId || !relPath) {
      if (st) st.textContent = 'Enter a file path such as index.html or style.css.';
      return;
    }
    const btn = ev.currentTarget;
    btn.disabled = true;
    if (st) st.textContent = `Saving ${relPath} & packing .oru…`;
    try {
      const res = await fetch(
        `/api/static-sites/${encodeURIComponent(subId)}/file?path=${encodeURIComponent(relPath)}`,
        {
          method: 'PUT',
          headers: { 'content-type': 'text/plain; charset=utf-8' },
          body: content,
        }
      );
      if (!res.ok) {
        const j = await res.json().catch(() => ({}));
        throw new Error(j.error || `HTTP ${res.status}`);
      }
      document.getElementById('siteBuilderEditorBox').hidden = true;
      await refreshSiteBuilderFiles();
      await refreshSubscriptions({ silent: true });
      if (st) st.textContent = `✅ Saved ${relPath} & packed updated .oru`;
      showToast(`✅ Saved ${relPath} & updated .oru`);
    } catch (err) {
      if (st) st.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    } finally {
      btn.disabled = false;
    }
  });
  document.getElementById('siteBuilderUploadInput')?.addEventListener('change', async (ev) => {
    const files = Array.from(ev.currentTarget.files || []);
    ev.currentTarget.value = '';
    const subId = activeSiteBuilderSubId;
    if (!files.length || !subId) return;
    const prefix = (document.getElementById('siteBuilderPrefixInput')?.value || '')
      .trim()
      .replace(/^\/+|\/+$/g, '');
    const st = document.getElementById('siteBuilderStatus');
    let okCount = 0;
    for (let i = 0; i < files.length; i++) {
      const f = files[i];
      const rel = prefix ? `${prefix}/${f.name}` : f.name;
      if (st) st.textContent = `Uploading ${i + 1}/${files.length}: ${rel}…`;
      try {
        const res = await fetch(
          `/api/static-sites/${encodeURIComponent(subId)}/file?path=${encodeURIComponent(rel)}`,
          {
            method: 'PUT',
            headers: { 'content-type': 'application/octet-stream' },
            body: f,
          }
        );
        if (!res.ok) {
          const j = await res.json().catch(() => ({}));
          throw new Error(j.error || `HTTP ${res.status}`);
        }
        okCount += 1;
      } catch (err) {
        if (st) st.textContent = `⚠️ Failed on ${rel}: ${err.message}`;
        showToast(`Upload failed (${rel}): ${err.message}`);
      }
    }
    await refreshSiteBuilderFiles();
    await refreshSubscriptions({ silent: true });
    if (okCount > 0) {
      if (st) st.textContent = `✅ Uploaded ${okCount} file(s) & packed updated .oru`;
      showToast(`✅ Uploaded ${okCount} file(s) & packed .oru`);
    }
  });
  document.getElementById('siteBuilderOpenViewerBtn')?.addEventListener('click', () => {
    const subId = activeSiteBuilderSubId;
    document.getElementById('siteBuilderModal')?.close();
    if (subId) void openReceivedBookInViewer(subId, 'book');
  });
  document.getElementById('siteBuilderShareQrBtn')?.addEventListener('click', () => {
    const subId = activeSiteBuilderSubId;
    const sub = (state.subscriptions || []).find((s) => s.id === subId);
    document.getElementById('siteBuilderModal')?.close();
    if (subId) openShareQrModal({ kind: 'received', id: subId, title: sub?.title || 'Static Site' });
  });

  // Direct Static Website Archive Upload (.zip / .oru)
  const uploadForm = document.getElementById('uploadStaticSiteForm');
  const dropZone = document.getElementById('staticDropZone');
  const fileInput = document.getElementById('staticArchiveInput');
  const browseBtn = document.getElementById('staticBrowseBtn');
  const fileChip = document.getElementById('staticFileChip');
  const fileChipLabel = document.getElementById('staticFileChipLabel');
  const clearFileBtn = document.getElementById('staticClearFileBtn');
  const uploadSubmitBtn = document.getElementById('staticUploadSubmitBtn');
  const uploadStatus = document.getElementById('staticUploadStatus');
  const uploadProgress = document.getElementById('staticUploadProgress');
  const uploadProgressLabel = document.getElementById('staticUploadProgressLabel');

  const setSelectedStaticFile = (file) => {
    selectedStaticArchiveFile = file || null;
    if (fileChip && fileChipLabel) {
      if (selectedStaticArchiveFile) {
        fileChip.hidden = false;
        fileChipLabel.textContent = `📦 ${selectedStaticArchiveFile.name} (${formatBytes(selectedStaticArchiveFile.size)})`;
      } else {
        fileChip.hidden = true;
        fileChipLabel.textContent = '';
      }
    }
    if (uploadStatus) uploadStatus.textContent = '';
  };

  browseBtn?.addEventListener('click', (ev) => {
    ev.stopPropagation();
    fileInput?.click();
  });
  dropZone?.addEventListener('click', (ev) => {
    if (ev.target.closest('button')) return;
    fileInput?.click();
  });
  dropZone?.addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter' || ev.key === ' ') {
      ev.preventDefault();
      fileInput?.click();
    }
  });
  dropZone?.addEventListener('dragover', (ev) => {
    ev.preventDefault();
    dropZone.classList.add('is-dragover');
  });
  dropZone?.addEventListener('dragleave', () => {
    dropZone.classList.remove('is-dragover');
  });
  dropZone?.addEventListener('drop', (ev) => {
    ev.preventDefault();
    dropZone.classList.remove('is-dragover');
    const file = ev.dataTransfer?.files?.[0];
    if (file) setSelectedStaticFile(file);
  });
  fileInput?.addEventListener('change', () => {
    const file = fileInput.files?.[0];
    if (file) setSelectedStaticFile(file);
  });
  clearFileBtn?.addEventListener('click', () => {
    if (fileInput) fileInput.value = '';
    setSelectedStaticFile(null);
  });

  uploadForm?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    if (!selectedStaticArchiveFile) {
      if (uploadStatus) uploadStatus.textContent = 'Select or drop a .zip static website or .oru archive first.';
      fileInput?.click();
      return;
    }
    const title = document.getElementById('staticTitleInput')?.value?.trim() || '';
    const author = document.getElementById('staticAuthorInput')?.value?.trim() || '';
    const description = document.getElementById('staticDescInput')?.value?.trim() || '';
    const openAfter = Boolean(document.getElementById('staticOpenAfterImport')?.checked);

    if (uploadSubmitBtn) uploadSubmitBtn.disabled = true;
    if (uploadProgress) uploadProgress.hidden = false;
    if (uploadProgressLabel) {
      uploadProgressLabel.textContent = `Importing ${selectedStaticArchiveFile.name} (${formatBytes(selectedStaticArchiveFile.size)})…`;
    }
    if (uploadStatus) uploadStatus.textContent = '';

    try {
      const sub = await uploadStaticSiteFile(selectedStaticArchiveFile, { title, author, description });
      uploadForm.reset();
      const openChk = document.getElementById('staticOpenAfterImport');
      if (openChk) openChk.checked = true;
      if (fileInput) fileInput.value = '';
      setSelectedStaticFile(null);
      justUpdatedIds.add(sub.id);
      setTimeout(() => { justUpdatedIds.delete(sub.id); }, 1800);
      await refreshSubscriptions({ silent: true });
      if (uploadStatus) uploadStatus.textContent = `✅ Imported "${sub.title}"`;
      showToast(`✅ Imported "${sub.title}" into Offline Library`);
      if (openAfter) {
        await openReceivedBookInViewer(sub.id, 'book');
      }
    } catch (err) {
      if (uploadStatus) uploadStatus.textContent = `⚠️ ${err.message}`;
      showToast(`Import failed: ${err.message}`);
    } finally {
      if (uploadSubmitBtn) uploadSubmitBtn.disabled = false;
      if (uploadProgress) uploadProgress.hidden = true;
    }
  });

  // In-place Replace (.zip / .oru) for existing uploaded static site cards
  const replaceInput = document.getElementById('replaceStaticArchiveInput');
  replaceInput?.addEventListener('change', async () => {
    const file = replaceInput.files?.[0];
    const targetId = pendingReplaceSubId;
    replaceInput.value = '';
    pendingReplaceSubId = null;
    if (!file || !targetId) return;

    subSyncState.set(targetId, {
      phase: 'downloading',
      label: `Uploading & converting ${file.name} (${formatBytes(file.size)})…`,
    });
    renderSubscriptions();
    try {
      const updated = await uploadStaticSiteFile(file, { replaceId: targetId });
      subSyncState.delete(targetId);
      justUpdatedIds.add(targetId);
      setTimeout(() => { justUpdatedIds.delete(targetId); }, 1800);
      await refreshSubscriptions({ silent: true });
      showToast(`✅ Replaced "${updated.title}" with ${file.name}`);
    } catch (err) {
      subSyncState.delete(targetId);
      await refreshSubscriptions({ silent: true });
      showToast(`Replace failed: ${err.message}`);
    }
  });
}

export async function refreshSubscriptions({ silent = false } = {}) {
  try {
    state.subscriptions = await api('/api/subscriptions');
    updateReceivedRailBadge();
    renderSubscriptions();
    if (state.viewerTarget?.kind === 'received' && state.viewerTarget.id) {
      const match = (state.subscriptions || []).find((s) => s.id === state.viewerTarget.id);
      if (match) setViewerToolbarMode(true, match);
    }
  } catch (err) {
    if (!silent) showToast(`Could not load subscriptions: ${err.message}`);
  }
}

export async function checkAllSubscriptionsNow() {
  const btn = document.getElementById('checkAllSubsBtn');
  if (btn) {
    btn.disabled = true;
    btn.textContent = '⏳ Checking…';
  }
  for (const s of state.subscriptions || []) {
    if (s.source_kind !== 'upload' && s.source_kind !== 'site_folder') {
      subSyncState.set(s.id, { phase: 'checking', label: 'Checking for updates…' });
    }
  }
  renderSubscriptions();
  try {
    state.subscriptions = await api('/api/subscriptions/check-all', { method: 'POST' });
    for (const s of state.subscriptions || []) subSyncState.delete(s.id);
    updateReceivedRailBadge();
    renderSubscriptions();
    const updates = state.subscriptions.filter((s) => s.has_update).length;
    showToast(updates ? `✨ ${updates} update${updates === 1 ? '' : 's'} available` : '✅ All subscriptions are up to date');
  } catch (err) {
    subSyncState.clear();
    renderSubscriptions();
    showToast(`Check failed: ${err.message}`);
  } finally {
    if (btn) {
      btn.disabled = false;
      btn.textContent = '🔄 Check all updates';
    }
  }
}

async function checkSubscriptionById(id, { silentUpToDate = false } = {}) {
  subSyncState.set(id, { phase: 'checking', label: 'Checking for updates…' });
  renderSubscriptions();
  if (state.viewerTarget?.kind === 'received' && state.viewerTarget.id === id && activeViewerSub) {
    setViewerToolbarMode(true, activeViewerSub);
  }
  try {
    const updated = await api(`/api/subscriptions/${encodeURIComponent(id)}/check`, { method: 'POST' });
    subSyncState.delete(id);
    await refreshSubscriptions({ silent: true });
    if (updated.has_update) {
      showToast(`✨ Update available for ${updated.title} (v${updated.available_edition || 'new'})`);
    } else if (!silentUpToDate) {
      showToast(`✅ ${updated.title} is up to date`);
    }
    return updated;
  } catch (err) {
    subSyncState.delete(id);
    await refreshSubscriptions({ silent: true });
    showToast(`Could not check updates: ${err.message}`);
    return null;
  }
}

async function receiveSubscriptionById(id, { reopenInViewer = false } = {}) {
  const subBefore = (state.subscriptions || []).find((s) => s.id === id) || activeViewerSub;
  const estSize = subBefore?.available_size_bytes
    ? ` (${formatBytes(subBefore.available_size_bytes)})`
    : '';
  subSyncState.set(id, {
    phase: 'downloading',
    label: `Downloading offline edition${estSize}…`,
  });
  renderSubscriptions();
  if (state.viewerTarget?.kind === 'received' && state.viewerTarget.id === id && subBefore) {
    setViewerToolbarMode(true, subBefore);
  }
  try {
    const rep = await api(`/api/subscriptions/${encodeURIComponent(id)}/receive`, { method: 'POST' });
    subSyncState.delete(id);
    justUpdatedIds.add(id);
    setTimeout(() => {
      justUpdatedIds.delete(id);
      document.querySelector(`.sub-card[data-sub-id="${CSS.escape(id)}"]`)?.classList.remove('just-updated');
    }, 1800);
    await refreshSubscriptions({ silent: true });
    const title = rep.subscription?.title || subBefore?.title || 'Subscription';
    const ed = rep.subscription?.installed_edition;
    const xferNote = rep.downloaded_files > 0
      ? ` · ${rep.downloaded_files} file${rep.downloaded_files === 1 ? '' : 's'} (${formatBytes(rep.downloaded_bytes)})`
      : '';
    showToast(ed ? `✅ ${title} updated to v${ed}${xferNote}` : `✅ ${rep.message || 'Synced latest edition'}`);
    if (reopenInViewer) {
      await openReceivedBookInViewer(id);
    }
  } catch (err) {
    subSyncState.delete(id);
    await refreshSubscriptions({ silent: true });
    showToast(`Update failed: ${err.message}`);
  }
}

function updateReceivedRailBadge() {
  const dot = document.getElementById('receivedUpdateDot');
  if (!dot) return;
  const unread = (state.subscriptions || []).reduce((n, s) => n + (Number(s.unread_count) || 0), 0);
  if (unread > 0) {
    dot.hidden = false;
    dot.textContent = unread > 99 ? '99+' : String(unread);
    dot.classList.add('has-count');
    dot.title = `${unread} unread update${unread === 1 ? '' : 's'}`;
  } else {
    dot.hidden = true;
    dot.textContent = '';
    dot.classList.remove('has-count');
  }
}

function sourceTransportLabel(kind) {
  if (kind === 'site_folder') return '📁 Editable site folder';
  if (kind === 'upload') return '📦 Uploaded archive';
  if (kind === 'lan') return '📡 Local Wi-Fi';
  if (kind === 'local') return '📁 Local folder';
  return '🌐 Internet';
}

function renderSubscriptions() {
  const list = document.getElementById('subscriptionsList');
  const countLabel = document.getElementById('subsCountLabel');
  if (!list) return;

  const subs = state.subscriptions || [];
  const updatesCount = subs.filter((s) => s.has_update).length;
  if (countLabel) {
    countLabel.textContent = subs.length
      ? `${subs.length} subscription${subs.length === 1 ? '' : 's'} · ${updatesCount ? `${updatesCount} update${updatesCount === 1 ? '' : 's'} available` : 'All synced'}`
      : 'No subscriptions yet — paste any website or Oru link above to preview and follow.';
  }

  list.innerHTML = '';
  if (!subs.length) {
    list.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:2rem;">📚</div>
        <strong>Your offline library is empty</strong>
        <span class="sub" style="max-inline-size:28rem;">Paste a website URL, Oru link, or scan a QR code to keep live offline editions that stay in sync whenever new updates arrive.</span>
      </div>`;
    return;
  }

  for (const sub of subs) {
    const isInstalled = Boolean(sub.installed_edition);
    const syncInfo = subSyncState.get(sub.id) || null;
    const isSyncing = Boolean(syncInfo);
    const status = buildStatusChipInfo(sub, syncInfo);
    const editionLabel = sub.installed_edition || sub.available_edition || '';
    const langChip = sub.language
      ? `<span class="lang-chip">${escapeHtml(sub.language.toUpperCase())}${sub.dir ? ` · ${escapeHtml(sub.dir.toUpperCase())}` : ''}</span>`
      : '';
    const editionChip = editionLabel
      ? `<span class="edition-chip" title="Edition v${escapeHtml(editionLabel)}">v${escapeHtml(editionLabel)}</span>`
      : '';

    const isSiteFolder = sub.source_kind === 'site_folder';
    const isUploaded = sub.source_kind === 'upload' || isSiteFolder;
    const isStaticZip = sub.site_kind === 'static_zip';
    const syncedAt = sub.installed_at || sub.last_checked_at;
    const secondaryParts = [];
    if (sub.author) secondaryParts.push(`By ${sub.author}`);
    if (isUploaded) {
      secondaryParts.push(
        syncedAt
          ? `Hosted offline · imported ${formatRelativeTime(syncedAt)}`
          : 'Hosted offline'
      );
    } else if (isInstalled) {
      secondaryParts.push(
        syncedAt
          ? `Offline copy · last synced ${formatRelativeTime(syncedAt)}`
          : 'Offline copy'
      );
    } else {
      secondaryParts.push('Not downloaded yet · ready to sync');
    }

    const sizeText = isInstalled && sub.installed_size_bytes
      ? formatBytes(sub.installed_size_bytes)
      : sub.available_size_bytes
        ? `~${formatBytes(sub.available_size_bytes)}`
        : '';
    const kindLabel = isStaticZip
      ? '📦 Static site (.zip)'
      : sub.site_kind === 'rss_site'
        ? '📰 RSS feed'
        : '📖 Oru edition';
    const typeBadge = isUploaded || isStaticZip
      ? `<span class="static-site-pill" title="Static website archive converted into an offline .oru book — ready to read offline or share over Wi-Fi.">${isUploaded ? '📦 Hosted Site' : '📦 Static Site'}</span>`
      : '<span class="sub-badge" title="Offline copy — updates arrive as new editions; subscribers cannot edit the original site.">☁️ Subscription</span>';
    const hasFeed = Boolean(sub.rss_feed_url || sub.site_kind === 'rss_site');

    const card = document.createElement('article');
    card.dataset.subId = sub.id;
    card.className = [
      'sub-card',
      sub.has_update && !isSyncing ? 'has-update' : '',
      isSyncing ? 'is-syncing' : '',
      justUpdatedIds.has(sub.id) ? 'just-updated' : '',
    ].filter(Boolean).join(' ');

    const receiveBtnLabel = isSyncing
      ? (syncInfo.phase === 'checking' ? '⏳ Checking…' : '⏳ Updating…')
      : !isInstalled
        ? `⬇ Download${sub.available_edition ? ` (v${escapeHtml(sub.available_edition)})` : ''}`
        : `⬇ Receive update${sub.available_edition ? ` (v${escapeHtml(sub.available_edition)})` : ''}`;

    const exportOruHref = `/api/subscriptions/${encodeURIComponent(sub.id)}/download-oru`;

    card.innerHTML = `
      <div class="sub-card-head">
        <div class="sub-card-identity">
          ${buildIdentityAvatarHtml({
            title: sub.title,
            faviconUrl: sub.favicon_url,
            siteKind: sub.site_kind,
            hasUpdate: sub.has_update && !isSyncing,
          })}
          <div class="sub-card-heading">
            <div class="sub-title-row">
              <strong dir="auto">${escapeHtml(sub.title || 'Subscription')}</strong>
              ${typeBadge}
              ${langChip}
              ${editionChip}
              <span class="status-chip ${status.cls}"><i class="status-dot"></i>${escapeHtml(status.label)}</span>
              ${sub.unread_count ? `<span class="unread-badge" title="${sub.unread_count} unread update${sub.unread_count === 1 ? '' : 's'}">${sub.unread_count > 99 ? '99+' : sub.unread_count}</span>` : ''}
            </div>
            <div class="sub-secondary-line">${escapeHtml(secondaryParts.join(' · '))}</div>
          </div>
        </div>
        <button type="button" class="tiny-btn danger sub-del-btn" title="${isUploaded ? 'Remove hosted site &amp; delete local copy' : 'Unsubscribe &amp; remove local copy'}" aria-label="Remove ${escapeHtml(sub.title || 'subscription')}">🗑</button>
      </div>

      ${isSyncing ? `
        <div class="sub-progress-wrap" role="status" aria-live="polite">
          <div class="sub" style="color:var(--fg);font-weight:600;">${escapeHtml(syncInfo.label)}</div>
          <div class="sub-progress-track"><i class="sub-progress-fill is-indeterminate"></i></div>
        </div>
      ` : ''}

      ${sub.last_error && !isSyncing ? `
        <div class="sub-error-row" role="alert">
          <span>⚠️ ${escapeHtml(sub.last_error)}</span>
          <button type="button" class="ghost-btn compact-btn sub-retry-btn">↻ Retry</button>
        </div>
      ` : ''}

      <div class="sub-meta-row">
        <span class="sub-meta-item">🕒 ${syncedAt ? `${isUploaded ? 'Imported' : 'Last synced'} ${escapeHtml(formatRelativeTime(syncedAt))}` : 'Never synced'}</span>
        <span class="sub-meta-item">${kindLabel}</span>
        <span class="sub-meta-item">${sourceTransportLabel(sub.source_kind)}</span>
        ${sizeText ? `<span class="sub-meta-item">💾 ${escapeHtml(sizeText)}</span>` : ''}
        ${isUploaded
          ? `<span class="sub-meta-item" style="margin-inline-start:auto;">${sub.pinned_offline ? '📌 Pinned offline' : '💾 Local archive'}</span>`
          : `<label class="check-row" style="font-size:0.75rem;margin-inline-start:auto;">
              <input type="checkbox" class="sub-auto-toggle" ${sub.auto_update ? 'checked' : ''} />
              <span>Auto-update: <strong>${sub.auto_update ? 'On' : 'Off'}</strong></span>
            </label>`}
      </div>

      <div class="sub-card-actions">
        <div class="row-gap" style="flex-wrap:wrap;">
          ${isInstalled ? `<button type="button" class="${sub.has_update ? 'ghost-btn' : 'primary-btn'} compact-btn sub-read-btn">📖 Open book</button>` : ''}
          ${isSiteFolder
            ? `<button type="button" class="ghost-btn compact-btn sub-edit-files-btn">📁 Edit Files</button>`
            : isUploaded
              ? `<button type="button" class="ghost-btn compact-btn sub-replace-btn" ${isSyncing ? 'disabled' : ''}>🔄 Replace .zip / .oru</button>`
              : (sub.has_update || !isInstalled)
                ? `<button type="button" class="primary-btn compact-btn sub-receive-btn" ${isSyncing ? 'disabled' : ''}>${receiveBtnLabel}</button>`
                : `<button type="button" class="ghost-btn compact-btn sub-check-btn" ${isSyncing ? 'disabled' : ''}>${isSyncing ? '⏳ Checking…' : '🔄 Check for updates'}</button>`}
          ${isSiteFolder
            ? `<a class="ghost-btn compact-btn" href="/api/static-sites/${encodeURIComponent(sub.id)}/download-zip" download title="Export site folder as .zip">⬇ Export .zip</a>`
            : ''}
          ${!isUploaded && isInstalled && sub.has_update
            ? `<button type="button" class="ghost-btn compact-btn sub-check-btn" ${isSyncing ? 'disabled' : ''} title="Re-check feed metadata">🔄 Re-check</button>`
            : ''}
          ${isInstalled && hasFeed
            ? `<button type="button" class="ghost-btn compact-btn sub-feed-btn">📰 Feed</button>`
            : ''}
          ${isInstalled && (isUploaded || isStaticZip)
            ? `<a class="ghost-btn compact-btn" href="${exportOruHref}" download title="Download compiled .oru archive">⬇ Export .oru</a>`
            : ''}
          ${sub.site_url
            ? `<a class="ghost-btn compact-btn" href="${escapeHtml(sub.site_url)}" target="_blank" rel="noopener noreferrer">🌐 Live site</a>`
            : ''}
          <button type="button" class="ghost-btn compact-btn sub-rules-btn" title="Download &amp; cache rules for this site">⚙️ Rules</button>
          <button type="button" class="ghost-btn compact-btn sub-share-btn" title="Share over Wi-Fi QR" aria-label="Share ${escapeHtml(sub.title || 'subscription')} via QR">${iconSvg('qrCode', 15)} <span>Share</span></button>
        </div>
      </div>

      <details class="sub-details">
        <summary>Details &amp; release notes</summary>
        <div class="sub-details-body">
          ${sub.description ? `<div dir="auto">${escapeHtml(sub.description)}</div>` : ''}
          ${sub.available_changelog ? `<div><strong>What’s new:</strong> <span dir="auto">${escapeHtml(sub.available_changelog)}</span></div>` : ''}
          ${sub.last_sync_summary ? `<div class="sub-details-note" title="Incremental sync reuses unchanged files automatically">${escapeHtml(sub.last_sync_summary)}</div>` : ''}
          <div class="sub-card-source" dir="ltr">${escapeHtml(sub.source)}</div>
          <div class="sub-details-note">${isUploaded ? 'Hosted locally as an offline .oru book. Use Replace .zip / .oru to publish a new build, or Share to send it to your phone over Wi-Fi.' : 'Updates arrive as new offline editions; the original site is never modified.'}</div>
        </div>
      </details>
    `;

    wireAvatarFallbacks(card);
    card.querySelector('.sub-read-btn')?.addEventListener('click', () => openReceivedBookInViewer(sub.id));
    card.querySelector('.sub-feed-btn')?.addEventListener('click', () => openReceivedBookInViewer(sub.id, 'feed'));
    card.querySelector('.sub-edit-files-btn')?.addEventListener('click', () => void openSiteBuilderModal(sub.id));
    card.querySelector('.sub-replace-btn')?.addEventListener('click', () => {
      pendingReplaceSubId = sub.id;
      document.getElementById('replaceStaticArchiveInput')?.click();
    });
    card.querySelector('.sub-share-btn')?.addEventListener('click', () => {
      openShareQrModal({ kind: 'received', id: sub.id, title: sub.title });
    });
    card.querySelector('.sub-rules-btn')?.addEventListener('click', () => {
      void openSubStorageModal(sub.id);
    });
    card.querySelector('.sub-receive-btn')?.addEventListener('click', () => {
      void receiveSubscriptionById(sub.id);
    });
    card.querySelector('.sub-check-btn')?.addEventListener('click', () => {
      void checkSubscriptionById(sub.id);
    });
    card.querySelector('.sub-retry-btn')?.addEventListener('click', () => {
      if (!isInstalled || sub.has_update) {
        void receiveSubscriptionById(sub.id);
      } else {
        void checkSubscriptionById(sub.id);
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
            ? `Auto-update enabled for ${sub.title}`
            : `Manual updates set for ${sub.title}`
        );
      } catch (err) {
        ev.currentTarget.checked = !checked;
        showToast(err.message);
      }
    });
    card.querySelector('.sub-del-btn')?.addEventListener('click', async () => {
      const ok = await showConfirmDialog(
        isUploaded ? 'Remove Hosted Static Site?' : 'Unsubscribe?',
        isUploaded
          ? `Remove "${sub.title}" and delete its local offline .oru copy?`
          : `Remove "${sub.title}" and delete its local offline copy? You can subscribe again anytime.`,
        isUploaded ? 'Remove' : 'Unsubscribe',
        true
      );
      if (!ok) return;
      await api(`/api/subscriptions/${encodeURIComponent(sub.id)}`, { method: 'DELETE' });
      await refreshSubscriptions({ silent: true });
      showToast(isUploaded ? `Removed ${sub.title}` : `Unsubscribed from ${sub.title}`);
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
