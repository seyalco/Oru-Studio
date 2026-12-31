// Oru Studio Native Desktop Entry Point — coordinates Navigation Rail, Topic Streams,
// Topic Inspector, Text-Maker MDX Studio, Journal Calendar, Media Vault, Built-in Viewer,
// Delta Publish, Command Palette (Ctrl+K), and Clean Desktop Lifecycle.

import { api, showConfirmDialog, showToast, wireGlobalToastAndLightbox } from './modules/api.js';
import { initInspector, renderInspector, setInspectorOpen } from './modules/inspector.js';
import {
  handleBookDeepLink,
  initPaletteAndModals,
  openCommandPalette,
  openMoveMessageModal,
  openScanQrModal,
  openShareQrModal,
  openTopicModal,
  showContextMenu,
} from './modules/palette.js';
import { cacheTopicPut, getActiveEntry, invalidateTopicCache, state } from './modules/state.js';
import {
  initStreamAndComposer,
  openScheduleModal,
  renderFolderTabs,
  renderMessageStream,
  renderTopicsSidebar,
  scrollToMessage,
} from './modules/stream.js';
import {
  applyEditMode,
  initTextMaker,
  openMessageInTextMaker,
  saveTextMakerMessage,
  syncTextMakerWithEntry,
} from './modules/textmaker.js';
import {
  checkAllSubscriptionsNow,
  compileAndLoadViewer,
  initSecondaryViews,
  loadOrCompileViewer,
  openQuickPublishModal,
  openReceivedBookInViewer,
  openSavedBookPage,
  openUploadStaticSitePanel,
  populateForms,
  refreshLanStatus,
  refreshReleaseInfo,
  refreshSubscriptions,
  renderJournalView,
  renderMediaVault,
} from './modules/views.js';
import { initSaved, openSavedItemById, refreshSaved, renderSavedView } from './modules/saved.js';
import {
  initExplore,
  openExploreTab,
  openGlobalSearchHit,
  refreshExploreDirectory,
  refreshUnifiedStream,
} from './modules/explore.js';
import { initSwipeNavigation } from './modules/gestures.js';

function applyLang(lang) {
  state.lang = lang === 'fa' ? 'fa' : 'en';
  localStorage.setItem('oru-studio-lang', state.lang);
  document.documentElement.lang = state.lang;
  document.documentElement.dir = state.lang === 'fa' ? 'rtl' : 'ltr';
  const sel = document.getElementById('uiLangSelect');
  if (sel) sel.value = state.lang;
}

const systemDarkQuery = window.matchMedia('(prefers-color-scheme: dark)');

function resolveEffectiveTheme(pref) {
  if (pref === 'light' || pref === 'dark') return pref;
  return systemDarkQuery.matches ? 'dark' : 'light';
}

function applyTheme(t) {
  const pref = t === 'light' || t === 'dark' || t === 'system' ? t : 'system';
  state.theme = pref;
  localStorage.setItem('oru-studio-theme', pref);
  const resolved = resolveEffectiveTheme(pref);
  document.documentElement.setAttribute('data-theme', resolved);

  const metaTheme = document.querySelector('meta[name="theme-color"]');
  if (metaTheme) metaTheme.setAttribute('content', resolved === 'light' ? '#ebe5d9' : '#0b0f19');

  const toggleBtn = document.getElementById('themeToggle');
  if (toggleBtn) {
    toggleBtn.textContent = resolved === 'dark' ? '☀️' : '🌙';
    toggleBtn.title = resolved === 'dark' ? 'Switch to Warm Paper Light Theme' : 'Switch to Midnight Dark Theme';
  }
  const sel = document.getElementById('uiThemeSelect');
  if (sel) sel.value = pref;

  try {
    if (window.OruAndroid && typeof window.OruAndroid.setTheme === 'function') {
      window.OruAndroid.setTheme(resolved);
    }
  } catch {}

  const vf = document.getElementById('builtinViewerFrame');
  try {
    vf?.contentDocument?.documentElement?.setAttribute('data-theme', resolved);
  } catch {}
  if (vf?.contentWindow) {
    vf.contentWindow.postMessage({ type: 'oru:theme', theme: resolved }, '*');
  }
}

systemDarkQuery.addEventListener?.('change', () => {
  if (state.theme === 'system') applyTheme('system');
});

function syncRailContext() {
  const isReadOnlyContext = state.viewerTarget?.kind === 'received';
  document.querySelectorAll('.rail-btn[data-author-only="1"]').forEach((btn) => {
    btn.hidden = isReadOnlyContext;
  });
}

/** Visible, dependency-free failure banner (the toast may not be wired yet). */
function reportFatal(message, err) {
  const el = document.createElement('div');
  el.setAttribute('role', 'alert');
  el.style.cssText =
    'position:fixed;top:1rem;left:50%;transform:translateX(-50%);z-index:9999;' +
    'background:#7f1d1d;color:#fff;padding:.85rem 1.15rem;border-radius:.7rem;max-width:44rem;' +
    'font:600 .85rem/1.45 system-ui,sans-serif;box-shadow:0 8px 26px rgba(0,0,0,.45);';
  el.textContent = `${message}${err?.message ? ` (${err.message})` : ''}`;
  document.body.appendChild(el);
}

function switchMode(mode, opts = {}) {
  if (mode !== 'viewer' && mode !== 'received' && mode !== 'explore' && state.viewerTarget?.kind === 'received') {
    state.viewerTarget = state.book ? { kind: 'authored', slug: state.book.meta.slug } : null;
  }
  syncRailContext();
  state.activeMode = mode;
  document.querySelectorAll('.rail-btn[data-mode]').forEach((b) => {
    const active = b.dataset.mode === mode;
    b.classList.toggle('active', active);
    if (active && window.matchMedia('(max-width: 820px)').matches) {
      try { b.scrollIntoView({ behavior: 'smooth', inline: 'nearest', block: 'nearest' }); } catch {}
    }
  });
  document.querySelectorAll('.mode-view').forEach((v) =>
    v.classList.toggle('active', v.id === `mode-${mode}`)
  );
  if (mode === 'journal') renderJournalView();
  if (mode === 'media') {
    state.mediaVisibleCount = 60;
    renderMediaVault();
  }
  if (mode === 'viewer' && !opts.preserveViewerTarget) {
    if (state.viewerTarget?.kind === 'received' && state.viewerTarget.id) {
      openReceivedBookInViewer(state.viewerTarget.id);
    } else {
      loadOrCompileViewer();
    }
  }
  if (mode === 'received') refreshSubscriptions();
  if (mode === 'explore') {
    void refreshUnifiedStream();
    void refreshExploreDirectory();
  }
  if (mode === 'saved') {
    renderSavedView();
    void refreshSaved({ silent: true });
  }
  if (mode === 'publish') {
    refreshLanStatus();
    refreshReleaseInfo();
  }
}

async function reloadBooks(preferredSlug = null) {
  state.books = await api('/api/books');
  if (state.books.length) {
    const target =
      preferredSlug && state.books.some((b) => b.slug === preferredSlug)
        ? preferredSlug
        : state.book?.meta?.slug && state.books.some((b) => b.slug === state.book.meta.slug)
          ? state.book.meta.slug
          : state.books[0].slug;
    await loadBook(target);
  }
}

let activeSelectSeq = 0;

function mergePageIntoActiveEntry(page) {
  const summary = page.entry;
  // Keep sidebar summary in sync without reloading the whole book!
  if (state.book?.entries) {
    const idx = state.book.entries.findIndex((e) => e.slug === summary.slug);
    if (idx !== -1) state.book.entries[idx] = { ...state.book.entries[idx], ...summary };
  }
  return {
    ...summary,
    messages: page.messages || [],
    total_count: page.total_count ?? (page.messages || []).length,
    has_more_before: Boolean(page.has_more_before),
    pinned_messages: page.pinned_messages || [],
    reply_previews: page.reply_previews || {},
  };
}

async function fetchEntryPage(bookSlug, entrySlug, opts = {}) {
  const qs = new URLSearchParams();
  qs.set('limit', String(opts.limit || 60));
  if (opts.before) qs.set('before', opts.before);
  if (opts.around) qs.set('around', opts.around);
  const page = await api(
    `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entrySlug)}/messages?${qs}`
  );
  return mergePageIntoActiveEntry(page);
}

async function loadBook(slug, opts = {}) {
  if (!slug) return;
  const switchingBook = state.book?.meta?.slug !== slug;
  if (switchingBook) {
    invalidateTopicCache();
    state.activeEntryData = null;
    state.sidebarScopeSlug = null;
  }
  const [summary, backlinks] = await Promise.all([
    api(`/api/books/${encodeURIComponent(slug)}/summary`),
    api(`/api/books/${encodeURIComponent(slug)}/backlinks`).catch(() => ({})),
  ]);
  state.book = summary;
  state.backlinks = backlinks || {};
  state.journalItems = null;
  if (!opts.preserveReadOnlyContext) {
    state.viewerTarget = { kind: 'authored', slug };
    syncRailContext();
  }
  populateForms();
  renderFolderTabs();
  renderTopicsSidebar();

  if (state.book.entries.length) {
    const nextEntry =
      state.entrySlug && state.book.entries.some((e) => e.slug === state.entrySlug)
        ? state.entrySlug
        : state.book.entries.find((e) => !e.archived)?.slug || state.book.entries[0].slug;
    await selectEntry(nextEntry, { ...opts, forceFetch: opts.forceFetch ?? !switchingBook });
  } else {
    state.entrySlug = null;
    state.activeEntryData = null;
    state.tmMsgId = null;
    document.getElementById('chatActive').hidden = true;
    document.getElementById('chatEmpty').hidden = false;
  }

  if (state.activeMode === 'journal') renderJournalView();
  if (state.activeMode === 'media') renderMediaVault();
}

async function reloadCurrentBook(opts = {}) {
  if (!state.book?.meta?.slug) return;
  if (opts.activeOnly && state.entrySlug) {
    await refreshActiveEntry(opts);
    return;
  }
  await loadBook(state.book.meta.slug, { ...opts, forceFetch: true });
}

async function refreshActiveEntry(opts = {}) {
  if (!state.book?.meta?.slug || !state.entrySlug) return;
  const bookSlug = state.book.meta.slug;
  const slug = state.entrySlug;
  invalidateTopicCache(slug);
  const [data, backlinks] = await Promise.all([
    fetchEntryPage(bookSlug, slug, {
      limit: Math.max(60, state.activeEntryData?.messages?.length || 60),
      around: opts.around,
    }),
    api(`/api/books/${encodeURIComponent(bookSlug)}/backlinks`).catch(() => state.backlinks),
  ]);
  state.backlinks = backlinks || state.backlinks;
  state.activeEntryData = data;
  cacheTopicPut(slug, data, document.getElementById('messageStream')?.scrollTop ?? null);
  renderTopicsSidebar();
  await renderMessageStream(data, opts);
  syncTextMakerWithEntry();
  if (state.inspectorOpen) renderInspector();
}

function setMobileChatOpen(open) {
  const layout = document.querySelector('#mode-notebook .messenger-layout');
  if (layout) layout.classList.toggle('mobile-chat-open', Boolean(open));
}

function paintTopicHeader(entry) {
  document.getElementById('chatEmpty').hidden = true;
  document.getElementById('chatActive').hidden = false;
  const av = document.getElementById('activeEntryAvatar');
  av.textContent = entry.icon || '📓';
  av.style.background = entry.color ? `${entry.color}28` : 'var(--accent-soft)';
  document.getElementById('activeEntryTitle').textContent = entry.title;

  // Render clickable Parent ancestor breadcrumb trail when this is a child topic
  const bc = document.getElementById('activeEntryBreadcrumb');
  if (bc) {
    const bySlug = new Map((state.book?.entries || []).map((e) => [e.slug, e]));
    const ancestors = [];
    const seen = new Set([entry.slug]);
    let cur = entry.parent_slug;
    while (cur && bySlug.has(cur) && !seen.has(cur)) {
      seen.add(cur);
      const node = bySlug.get(cur);
      ancestors.unshift(node);
      cur = node.parent_slug;
    }
    bc.innerHTML = '';
    if (ancestors.length) {
      bc.hidden = false;
      ancestors.forEach((anc, idx) => {
        if (idx > 0) {
          const sep = document.createElement('span');
          sep.textContent = '›';
          bc.appendChild(sep);
        }
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.textContent = `${anc.icon || '📓'} ${anc.title}`;
        btn.addEventListener('click', (ev) => {
          ev.stopPropagation();
          state.sidebarScopeSlug = anc.slug;
          selectEntry(anc.slug, { openMobileChat: true });
        });
        bc.appendChild(btn);
      });
      const tail = document.createElement('span');
      tail.textContent = '›';
      bc.appendChild(tail);
    } else {
      bc.hidden = true;
    }
  }

  const parts = [];
  if (entry.folder) parts.push(entry.folder);
  parts.push(entry.locale);
  const childCount = (state.book?.entries || []).filter((e) => e.parent_slug === entry.slug).length;
  if (childCount > 0) parts.push(`${childCount} sub-topic${childCount === 1 ? '' : 's'}`);
  if (entry.tags?.length) parts.push(entry.tags.map((t) => `#${t}`).join(' '));
  document.getElementById('activeEntryMeta').textContent = parts.join(' · ');
  document.getElementById('pinEntryBtn').classList.toggle('active-pill', Boolean(entry.pinned));
}

async function selectEntry(slug, opts = {}) {
  if (state.tmDirty && state.tmMsgId && state.entrySlug && state.entrySlug !== slug) {
    await saveTextMakerMessage({ reload: false });
  }
  const streamEl = document.getElementById('messageStream');
  // Remember exact scroll position of the previous topic in LRU cache!
  if (state.entrySlug && state.activeEntryData && state.activeEntryData.slug === state.entrySlug) {
    cacheTopicPut(state.entrySlug, state.activeEntryData, streamEl?.scrollTop ?? null);
  }

  const summary = (state.book?.entries || []).find((e) => e.slug === slug);
  if (!summary) return;
  const bookSlug = state.book.meta.slug;
  const seq = ++activeSelectSeq;

  state.entrySlug = slug;
  state.pinnedCycleIdx = 0;
  if (opts.openMobileChat) setMobileChatOpen(true);

  // Immediately paint topic header & highlight sidebar (0ms visual response!)
  paintTopicHeader(summary);
  renderTopicsSidebar();

  const cached = !opts.forceFetch && !opts.around ? state.topicCache.get(slug) : null;
  if (cached && cached.updatedAt === (summary.updated_at || '')) {
    state.activeEntryData = cached.data;
    await renderMessageStream(cached.data, {
      ...opts,
      restoreScrollTop: opts.preserveScroll ? undefined : cached.scrollTop,
    });
    syncTextMakerWithEntry();
    if (state.inspectorOpen) renderInspector();
    return;
  }

  const data = await fetchEntryPage(bookSlug, slug, {
    limit: 60,
    around: opts.around,
  });
  if (seq !== activeSelectSeq) return; // User clicked another topic while in flight.

  state.activeEntryData = data;
  cacheTopicPut(slug, data, null);
  paintTopicHeader(data);
  renderTopicsSidebar();
  await renderMessageStream(data, opts);
  syncTextMakerWithEntry();
  if (state.inspectorOpen) renderInspector();
}

async function jumpToTopic(slug, msgId = null) {
  switchMode('notebook');
  state.activeFolder = 'All';
  const target = (state.book?.entries || []).find((e) => e.slug === slug);
  if (target) {
    const hasKids = (state.book?.entries || []).some((e) => e.parent_slug === target.slug);
    state.sidebarScopeSlug = target.parent_slug || (hasKids ? target.slug : null);
  }
  renderFolderTabs();
  await selectEntry(slug, { openMobileChat: true, around: msgId || undefined });
  if (msgId) {
    setTimeout(() => scrollToMessage(msgId), 40);
  }
}

// Distraction-Free Fullscreen / Immersive Reading Mode (Android system bars + Desktop Fullscreen + Chrome-free CSS)
let isAppFullscreen = false;
let fsRevealTimer = null;

function hideFullscreenExitPill() {
  clearTimeout(fsRevealTimer);
  fsRevealTimer = null;
  document.getElementById('fullscreenExitBtn')?.classList.remove('is-revealed');
}

function revealFullscreenExitPill(durationMs = 3500) {
  if (!isAppFullscreen) return;
  const exitBtn = document.getElementById('fullscreenExitBtn');
  if (!exitBtn) return;
  exitBtn.hidden = false;
  exitBtn.classList.add('is-revealed');
  clearTimeout(fsRevealTimer);
  if (durationMs > 0) {
    fsRevealTimer = setTimeout(() => {
      exitBtn.classList.remove('is-revealed');
    }, durationMs);
  }
}

window.__oruRevealFullscreenExit = () => revealFullscreenExitPill(3500);

function setFullscreenMode(enabled, { syncBrowser = true } = {}) {
  const on = Boolean(enabled);
  isAppFullscreen = on;
  document.body.classList.toggle('is-fullscreen', on);
  const edgeZone = document.getElementById('fullscreenEdgeZone');
  if (edgeZone) edgeZone.hidden = !on;
  const exitBtn = document.getElementById('fullscreenExitBtn');
  if (exitBtn) {
    exitBtn.hidden = !on;
    exitBtn.classList.remove('is-revealed');
  }
  clearTimeout(fsRevealTimer);
  fsRevealTimer = null;

  const railFsBtn = document.getElementById('railFullscreenBtn');
  if (railFsBtn) {
    railFsBtn.classList.toggle('active', on);
    railFsBtn.setAttribute('aria-pressed', on ? 'true' : 'false');
  }
  const viewerFsBtn = document.getElementById('viewerFullscreenBtn');
  if (viewerFsBtn) {
    viewerFsBtn.textContent = on ? '✕ Exit Fullscreen' : '⛶ Fullscreen';
    viewerFsBtn.setAttribute('aria-pressed', on ? 'true' : 'false');
  }
  if (on) {
    const isAndroid = Boolean(window.OruAndroid && window.OruAndroid.isAndroid?.());
    showToast(isAndroid
      ? 'Fullscreen — swipe down from top or press Back to exit'
      : 'Fullscreen — move cursor to top edge or press Esc to exit');
  }
  // Native Android immersive status/nav bar hiding
  try {
    if (window.OruAndroid && typeof window.OruAndroid.setFullscreen === 'function') {
      window.OruAndroid.setFullscreen(on);
      return;
    }
  } catch {}
  // Desktop / standard browser Fullscreen API (gracefully optional in WebViews)
  if (syncBrowser) {
    try {
      if (on && !document.fullscreenElement && document.documentElement.requestFullscreen) {
        Promise.resolve(document.documentElement.requestFullscreen()).catch(() => {});
      } else if (!on && document.fullscreenElement && document.exitFullscreen) {
        Promise.resolve(document.exitFullscreen()).catch(() => {});
      }
    } catch {}
  }
}
function toggleFullscreenMode() {
  setFullscreenMode(!isAppFullscreen);
}

// Reveal exit pill ONLY when pulling down from top edge (touch) or hovering top edge (desktop)
(() => {
  const edgeZone = document.getElementById('fullscreenEdgeZone');
  const exitBtn = document.getElementById('fullscreenExitBtn');
  let touchStartY = null;
  if (edgeZone) {
    edgeZone.addEventListener('mouseenter', () => revealFullscreenExitPill(3000));
    edgeZone.addEventListener('touchstart', (e) => {
      touchStartY = e.touches?.[0]?.clientY ?? 0;
    }, { passive: true });
    edgeZone.addEventListener('touchmove', (e) => {
      if (touchStartY == null) return;
      const y = e.touches?.[0]?.clientY ?? 0;
      if (y - touchStartY >= 18) {
        touchStartY = null;
        revealFullscreenExitPill(3500);
      }
    }, { passive: true });
    edgeZone.addEventListener('touchend', () => { touchStartY = null; }, { passive: true });
    edgeZone.addEventListener('click', () => revealFullscreenExitPill(3500));
  }
  if (exitBtn) {
    exitBtn.addEventListener('mouseenter', () => clearTimeout(fsRevealTimer));
    exitBtn.addEventListener('mouseleave', () => {
      if (isAppFullscreen) {
        fsRevealTimer = setTimeout(hideFullscreenExitPill, 1500);
      }
    });
  }
  // Also catch top-edge downward swipe anywhere on the main document (e.g. Feed / Notebook fullscreen)
  let docStartY = null;
  document.addEventListener('touchstart', (e) => {
    if (!isAppFullscreen) return;
    const y = e.touches?.[0]?.clientY ?? 999;
    docStartY = y <= 56 ? y : null;
  }, { passive: true });
  document.addEventListener('touchmove', (e) => {
    if (!isAppFullscreen || docStartY == null) return;
    const y = e.touches?.[0]?.clientY ?? 0;
    if (y - docStartY >= 24) {
      docStartY = null;
      revealFullscreenExitPill(3500);
    }
  }, { passive: true });
  document.addEventListener('touchend', () => { docStartY = null; }, { passive: true });
})();

document.getElementById('viewerFullscreenBtn')?.addEventListener('click', toggleFullscreenMode);
document.getElementById('railFullscreenBtn')?.addEventListener('click', toggleFullscreenMode);
document.getElementById('fullscreenExitBtn')?.addEventListener('click', () => setFullscreenMode(false));
document.addEventListener('fullscreenchange', () => {
  if (!document.fullscreenElement && isAppFullscreen && !(window.OruAndroid && window.OruAndroid.isAndroid?.())) {
    setFullscreenMode(false, { syncBrowser: false });
  }
});

// Wire Navigation Rail & Global Keyboard Shortcuts
document.querySelectorAll('.rail-btn[data-mode]').forEach((btn) => {
  btn.addEventListener('click', () => switchMode(btn.dataset.mode));
});
document.getElementById('themeToggle')?.addEventListener('click', () => {
  const cur = resolveEffectiveTheme(state.theme);
  applyTheme(cur === 'dark' ? 'light' : 'dark');
});
document.getElementById('uiThemeSelect')?.addEventListener('change', (e) => {
  applyTheme(e.target.value);
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'F11') {
    e.preventDefault();
    toggleFullscreenMode();
  } else if (e.key === 'Escape' && isAppFullscreen) {
    const anyModal = document.querySelector('.modal-backdrop:not([hidden])');
    if (!anyModal) {
      e.preventDefault();
      setFullscreenMode(false);
    }
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    openCommandPalette();
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'n' && !e.shiftKey) {
    e.preventDefault();
    openTopicModal(null);
  }
});

// Wire modular subsystems
const sharedCallbacks = {
  applyLang,
  switchMode,
  loadBook,
  reloadBooks,
  reloadCurrentBook,
  refreshActiveEntry,
  selectEntry,
  jumpToTopic,
  scrollToMessage,
  openTopicModal,
  openMoveMessageModal,
  openMessageInTextMaker,
  renderInspector,
  showContextMenu,
  quitStudio,
  openScheduleModal,
  openQuickPublishModal,
  openReceivedBookInViewer,
  openSavedBookPage,
  openSavedItemById,
  openUploadStaticSitePanel,
  openExploreTab,
  openGlobalSearchHit,
  refreshSubscriptions,
  checkAllSubscriptionsNow,
  /** Ctrl+K shortcut: jump straight to the Journal's upcoming queue. */
  viewUpcomingQueue() {
    state.journalFilter = 'upcoming';
    switchMode('journal');
  },
};

try {
  wireGlobalToastAndLightbox();
  initPaletteAndModals(sharedCallbacks);
  initInspector(sharedCallbacks);
  initTextMaker(sharedCallbacks);
  initStreamAndComposer(sharedCallbacks);
  initSecondaryViews(sharedCallbacks);
  initSaved(sharedCallbacks);
  initExplore(sharedCallbacks);
  initSwipeNavigation({
    switchMode,
    setMobileChatOpen,
    setInspectorOpen,
    popSidebarScope() {
      if (!state.sidebarScopeSlug) return false;
      const curParent = (state.book?.entries || []).find((e) => e.slug === state.sidebarScopeSlug);
      state.sidebarScopeSlug = curParent?.parent_slug || null;
      renderTopicsSidebar();
      return true;
    },
  });

  applyLang(state.lang);
  applyTheme(state.theme);
  applyEditMode(state.editMode);
  setInspectorOpen(state.inspectorOpen);
} catch (err) {
  console.error('Oru Studio: UI bootstrap failed', err);
  reportFatal('Oru Studio could not start its interface.', err);
  throw err;
}

reloadBooks().catch((err) => {
  console.error('Oru Studio: could not load books', err);
  reportFatal('Oru Studio could not load your books.', err);
});
refreshSubscriptions({ silent: true });
refreshSaved({ silent: true });

// Graceful desktop lifecycle heartbeat + 1-click Quit (using custom confirm modal!)
const sendHeartbeat = () => {
  fetch('/api/heartbeat', { method: 'POST', keepalive: true }).catch(() => {});
};
sendHeartbeat();
setInterval(sendHeartbeat, 5000);
window.addEventListener('pagehide', () => {
  navigator.sendBeacon?.('/api/tab-closing');
});

/**
 * Graceful desktop shutdown: confirm, stop the local service, then close.
 * Exposed both on the Settings "Session" card and in the Ctrl+K palette.
 */
async function quitStudio() {
  const ok = await showConfirmDialog(
    'Quit Oru Studio?',
    'Stop the local Oru Studio service and free the port cleanly.',
    'Quit',
    true
  );
  if (!ok) return;
  try {
    await fetch('/api/shutdown', { method: 'POST' });
  } catch {}
  if (window.OruAndroid?.closeApp) {
    window.OruAndroid.closeApp();
    return;
  }
  window.close();
  document.body.innerHTML =
    '<main style="padding:3rem;text-align:center;font-family:system-ui,sans-serif;"><h2>Oru Studio stopped cleanly.</h2><p>You can close this window or reopen Oru Studio anytime from your Applications menu.</p></main>';
}

document.getElementById('quitStudioBtn')?.addEventListener('click', quitStudio);
document.getElementById('mobileBackToTopicsBtn')?.addEventListener('click', () => setMobileChatOpen(false));

// Incoming `oru://subscribe?url=...` and `oru://import-source?...` deep links (from Android QR scan / OS handler)
window.__oruHandleDeepLink = (rawLink) => {
  handleBookDeepLink(rawLink, { autoUpdate: false, receiveNow: false, closeModal: true });
};

// Android hardware/gesture Back navigation: unwind overlays & mobile drill-down before exiting.
window.__oruHandleAndroidBack = () => {
  if (isAppFullscreen) {
    setFullscreenMode(false);
    return 'handled';
  }
  const lightbox = document.getElementById('lightboxOverlay');
  if (lightbox && !lightbox.hidden) {
    lightbox.hidden = true;
    return 'handled';
  }
  const emojiPop = document.getElementById('emojiPopover');
  if (emojiPop && !emojiPop.hidden) {
    emojiPop.hidden = true;
    return 'handled';
  }
  const ctxMenu = document.getElementById('contextMenu');
  if (ctxMenu && !ctxMenu.hidden) {
    ctxMenu.hidden = true;
    return 'handled';
  }
  const openModal = document.querySelector('.modal-backdrop:not([hidden])');
  if (openModal) {
    openModal.hidden = true;
    return 'handled';
  }
  if (state.inspectorOpen) {
    setInspectorOpen(false);
    return 'handled';
  }
  if (state.editMode === 'textmaker') {
    applyEditMode('instant');
    return 'handled';
  }
  if (state.activeMode !== 'notebook') {
    switchMode('notebook');
    return 'handled';
  }
  const layout = document.querySelector('#mode-notebook .messenger-layout');
  if (window.matchMedia('(max-width: 820px)').matches && layout?.classList.contains('mobile-chat-open')) {
    setMobileChatOpen(false);
    return 'handled';
  }
  if (state.sidebarScopeSlug) {
    const curParent = (state.book?.entries || []).find((e) => e.slug === state.sidebarScopeSlug);
    state.sidebarScopeSlug = curParent?.parent_slug || null;
    renderTopicsSidebar();
    return 'handled';
  }
  return 'exit';
};
