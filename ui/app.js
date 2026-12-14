// Oru Studio Native Desktop Entry Point — coordinates Navigation Rail, Topic Streams,
// Topic Inspector, Text-Maker MDX Studio, Journal Calendar, Media Vault, Built-in Viewer,
// Delta Publish, Command Palette (Ctrl+K), and Clean Desktop Lifecycle.

import { api, showConfirmDialog, showToast, wireGlobalToastAndLightbox } from './modules/api.js';
import { initInspector, renderInspector, setInspectorOpen } from './modules/inspector.js';
import {
  initPaletteAndModals,
  openCommandPalette,
  openMoveMessageModal,
  openTopicModal,
  showContextMenu,
} from './modules/palette.js';
import { getActiveEntry, state } from './modules/state.js';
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
  compileAndLoadViewer,
  initSecondaryViews,
  loadOrCompileViewer,
  populateForms,
  refreshLanStatus,
  renderJournalView,
  renderMediaVault,
} from './modules/views.js';

function applyLang(lang) {
  state.lang = lang === 'fa' ? 'fa' : 'en';
  localStorage.setItem('oru-studio-lang', state.lang);
  document.documentElement.lang = state.lang;
  document.documentElement.dir = state.lang === 'fa' ? 'rtl' : 'ltr';
  const sel = document.getElementById('uiLangSelect');
  if (sel) sel.value = state.lang;
}

function applyTheme(t) {
  state.theme = t === 'light' ? 'light' : 'dark';
  localStorage.setItem('oru-studio-theme', state.theme);
  document.documentElement.setAttribute('data-theme', state.theme);
  const vf = document.getElementById('builtinViewerFrame');
  if (vf?.contentWindow) {
    vf.contentWindow.postMessage({ type: 'oru:theme', theme: state.theme }, '*');
  }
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

function switchMode(mode) {
  state.activeMode = mode;
  document.querySelectorAll('.rail-btn[data-mode]').forEach((b) =>
    b.classList.toggle('active', b.dataset.mode === mode)
  );
  document.querySelectorAll('.mode-view').forEach((v) =>
    v.classList.toggle('active', v.id === `mode-${mode}`)
  );
  if (mode === 'journal') renderJournalView();
  if (mode === 'media') {
    state.mediaVisibleCount = 60;
    renderMediaVault();
  }
  if (mode === 'viewer') loadOrCompileViewer();
  if (mode === 'publish') refreshLanStatus();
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

async function loadBook(slug, opts = {}) {
  if (!slug) return;
  const [book, backlinks] = await Promise.all([
    api(`/api/books/${encodeURIComponent(slug)}`),
    api(`/api/books/${encodeURIComponent(slug)}/backlinks`).catch(() => ({})),
  ]);
  state.book = book;
  state.backlinks = backlinks || {};
  populateForms();
  renderFolderTabs();
  renderTopicsSidebar();

  if (state.book.entries.length) {
    const nextEntry =
      state.entrySlug && state.book.entries.some((e) => e.slug === state.entrySlug)
        ? state.entrySlug
        : state.book.entries.find((e) => !e.archived)?.slug || state.book.entries[0].slug;
    await selectEntry(nextEntry, opts);
  } else {
    state.entrySlug = null;
    state.tmMsgId = null;
    document.getElementById('chatActive').hidden = true;
    document.getElementById('chatEmpty').hidden = false;
  }

  if (state.activeMode === 'journal') renderJournalView();
  if (state.activeMode === 'media') renderMediaVault();
}

async function reloadCurrentBook(opts = {}) {
  if (state.book?.meta?.slug) {
    await loadBook(state.book.meta.slug, opts);
  }
}

function setMobileChatOpen(open) {
  const layout = document.querySelector('#mode-notebook .messenger-layout');
  if (layout) layout.classList.toggle('mobile-chat-open', Boolean(open));
}

async function selectEntry(slug, opts = {}) {
  if (state.tmDirty && state.tmMsgId && state.entrySlug && state.entrySlug !== slug) {
    await saveTextMakerMessage({ reload: false });
  }
  if (state.entrySlug !== slug) {
    state.streamVisibleCount = 60;
  }
  state.entrySlug = slug;
  state.pinnedCycleIdx = 0;
  const entry = getActiveEntry();
  if (!entry) return;

  if (opts.openMobileChat) setMobileChatOpen(true);

  document.getElementById('chatEmpty').hidden = true;
  document.getElementById('chatActive').hidden = false;
  const av = document.getElementById('activeEntryAvatar');
  av.textContent = entry.icon || '📓';
  av.style.background = entry.color ? `${entry.color}28` : 'var(--accent-soft)';
  document.getElementById('activeEntryTitle').textContent = entry.title;
  const parts = [];
  if (entry.folder) parts.push(entry.folder);
  parts.push(entry.locale);
  if (entry.tags?.length) parts.push(entry.tags.map((t) => `#${t}`).join(' '));
  document.getElementById('activeEntryMeta').textContent = parts.join(' · ');
  document.getElementById('pinEntryBtn').classList.toggle('active-pill', Boolean(entry.pinned));

  renderTopicsSidebar();
  await renderMessageStream(entry, opts);
  syncTextMakerWithEntry();
  if (state.inspectorOpen) renderInspector();
}

async function jumpToTopic(slug, msgId = null) {
  switchMode('notebook');
  state.activeFolder = 'All';
  renderFolderTabs();
  await selectEntry(slug, { openMobileChat: true });
  if (msgId) {
    setTimeout(() => scrollToMessage(msgId), 40);
  }
}

// Wire Navigation Rail & Global Keyboard Shortcuts
document.querySelectorAll('.rail-btn[data-mode]').forEach((btn) => {
  btn.addEventListener('click', () => switchMode(btn.dataset.mode));
});
document.getElementById('themeToggle').addEventListener('click', () =>
  applyTheme(state.theme === 'dark' ? 'light' : 'dark')
);

document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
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

// Android hardware/gesture Back navigation: unwind overlays & mobile drill-down before exiting.
window.__oruHandleAndroidBack = () => {
  const lightbox = document.getElementById('lightboxOverlay');
  if (lightbox && !lightbox.hidden) {
    lightbox.hidden = true;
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
  return 'exit';
};
