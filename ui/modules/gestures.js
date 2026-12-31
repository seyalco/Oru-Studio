// Oru Studio Touch Swipe Navigation — context-aware Swipe Left / Swipe Right gestures
// for Android & touch devices across primary views, mobile topic threads, Feed articles,
// and fullscreen book chapters, with strict conflict guards against vertical scrolling,
// Android system edge-back, modals, text selection, and horizontally scrollable bars.

import { state } from './state.js';

const EDGE_MARGIN_PX = 22;
const AXIS_LOCK_PX = 12;
const AXIS_RATIO = 1.35;
const PILL_SHOW_PX = 28;
const COMMIT_DIST_PX = 64;
const FLICK_DIST_PX = 44;
const FLICK_MAX_MS = 260;

const MODE_LABELS = {
  notebook: '💬 Topics',
  journal: '📅 Journal',
  media: '🗂️ Media',
  viewer: '📖 Viewer',
  explore: '🧭 Explore',
  received: '📥 Library',
  saved: '🔖 Saved',
  publish: '☁️ Publish',
  settings: '⚙️ Settings',
};

const NO_SWIPE_SELECTOR = [
  'input',
  'textarea',
  'select',
  '[contenteditable="true"]',
  '[contenteditable=""]',
  'audio',
  'video',
  'canvas',
  '[data-no-swipe]',
  '.nav-rail',
  '.viewer-toolbar',
  '.composer-bar',
  '.composer-tools',
].join(',');

const attachedDocs = new WeakSet();

function isRtl() {
  return document.documentElement.dir === 'rtl';
}

function hasBlockingOverlay() {
  if (document.querySelector('dialog[open]')) return true;
  if (document.querySelector('.modal-backdrop:not([hidden])')) return true;
  const ids = [
    'lightboxOverlay',
    'contextMenu',
    'emojiPopover',
    'viewerMoreMenu',
    'composerToolsMenu',
    'chatHeaderMoreMenu',
    'vaultFooterMoreMenu',
  ];
  for (const id of ids) {
    const el = document.getElementById(id);
    if (el && !el.hidden) return true;
  }
  return false;
}

function hasActiveSelection(doc) {
  try {
    const sel = doc?.defaultView?.getSelection?.();
    return Boolean(sel && !sel.isCollapsed && sel.toString().trim().length > 0);
  } catch {
    return false;
  }
}

function isInsideHorizontalScroller(target, doc) {
  const win = doc?.defaultView || window;
  let el = target && target.nodeType === 1 ? target : target?.parentElement;
  while (el && el !== doc.body && el !== doc.documentElement) {
    if (el.matches?.(NO_SWIPE_SELECTOR)) return true;
    try {
      if (el.scrollWidth > el.clientWidth + 4) {
        const ox = win.getComputedStyle(el).overflowX;
        if (ox === 'auto' || ox === 'scroll') return true;
      }
    } catch {}
    el = el.parentElement;
  }
  return false;
}

function getVisibleModes() {
  return Array.from(document.querySelectorAll('.rail-btn[data-mode]'))
    .filter((btn) => !btn.hidden && btn.offsetParent !== null)
    .map((btn) => btn.dataset.mode);
}

function animateElementSlide(el, visualDirection) {
  if (!el) return;
  const cls = visualDirection > 0 ? 'mode-slide-from-right' : 'mode-slide-from-left';
  el.classList.remove('mode-slide-from-right', 'mode-slide-from-left');
  // Force reflow so consecutive swipes in the same direction always replay cleanly.
  void el.offsetWidth;
  el.classList.add(cls);
  const cleanup = () => el.classList.remove(cls);
  el.addEventListener('animationend', cleanup, { once: true });
  setTimeout(cleanup, 260);
}

function truncateLabel(text, maxLen = 24) {
  const s = String(text || '').trim();
  return s.length > maxLen ? `${s.slice(0, maxLen - 1)}…` : s;
}

export function initSwipeNavigation(callbacks = {}) {
  const { switchMode, setMobileChatOpen, setInspectorOpen, popSidebarScope } = callbacks;
  const pill = document.getElementById('swipeNavPill');
  let pillHideTimer = null;

  function hidePill() {
    clearTimeout(pillHideTimer);
    pillHideTimer = null;
    if (!pill) return;
    pill.classList.remove('is-visible', 'is-ready', 'dir-left', 'dir-right');
    pillHideTimer = setTimeout(() => {
      if (!pill.classList.contains('is-visible')) pill.hidden = true;
    }, 180);
  }

  function showPill(label, visualDir, ready) {
    if (!pill) return;
    clearTimeout(pillHideTimer);
    pillHideTimer = null;
    pill.hidden = false;
    pill.textContent = label;
    pill.classList.toggle('dir-right', visualDir > 0);
    pill.classList.toggle('dir-left', visualDir < 0);
    pill.classList.toggle('is-ready', Boolean(ready));
    // Ensure transition runs after unhiding.
    requestAnimationFrame(() => {
      if (!pill.hidden) pill.classList.add('is-visible');
    });
  }

  /**
   * Resolve what a swipe in logical direction `dir` (+1 = Next, -1 = Previous/Back)
   * should do in the current UI context. `visualDir` (+1 = finger moved left / reveal right,
   * -1 = finger moved right / reveal left) drives directional slide animation and pill side.
   */
  function resolveSwipeAction(dir, visualDir) {
    const rtl = isRtl();
    const arrow = (isNext) => (rtl ? (isNext ? '←' : '→') : isNext ? '→' : '←');

    // 0. Mobile Inspector overlay drawer open — swipe back closes it without switching pages behind it.
    if (state.inspectorOpen && window.matchMedia('(max-width: 1120px)').matches) {
      if (dir === -1 && typeof setInspectorOpen === 'function') {
        return {
          label: `${arrow(false)} Close Inspector`,
          run: () => setInspectorOpen(false),
        };
      }
      return null;
    }

    // 1. Fullscreen reading mode: only step chapters / feed articles inside Viewer; stay calm elsewhere.
    if (document.body.classList.contains('is-fullscreen')) {
      if (state.activeMode !== 'viewer') return null;

      const feedStage = document.getElementById('viewerFeedStage');
      const feedVisible = Boolean(feedStage && !feedStage.hidden);
      if (feedVisible) {
        const prevBtn = document.getElementById('feedArticlePrevBtn');
        const nextBtn = document.getElementById('feedArticleNextBtn');
        if (dir === -1 && prevBtn && !prevBtn.disabled) {
          return {
            label: `${arrow(false)} Newer article`,
            run: () => prevBtn.click(),
          };
        }
        if (dir === 1 && nextBtn && !nextBtn.disabled) {
          return {
            label: `Older article ${arrow(true)}`,
            run: () => nextBtn.click(),
          };
        }
        return null;
      }

      const tocSel = document.getElementById('viewerTocSelect');
      if (tocSel && !tocSel.hidden && tocSel.options.length > 1) {
        const nextIdx = tocSel.selectedIndex + dir;
        if (nextIdx >= 0 && nextIdx < tocSel.options.length) {
          const title = truncateLabel(tocSel.options[nextIdx]?.textContent || 'Page');
          return {
            label: dir > 0 ? `${title} ${arrow(true)}` : `${arrow(false)} ${title}`,
            run: () => {
              tocSel.selectedIndex = nextIdx;
              tocSel.dispatchEvent(new Event('change', { bubbles: true }));
            },
          };
        }
      }
      return null;
    }

    // 2. Mobile Notebook Chat open: swipe back returns to Topics list (Telegram-style drill-down).
    if (state.activeMode === 'notebook' && window.matchMedia('(max-width: 820px)').matches) {
      const layout = document.querySelector('#mode-notebook .messenger-layout');
      if (layout?.classList.contains('mobile-chat-open') && dir === -1 && typeof setMobileChatOpen === 'function') {
        return {
          label: `${arrow(false)} Topics`,
          run: () => {
            setMobileChatOpen(false);
            animateElementSlide(layout.querySelector('.topics-sidebar'), visualDir);
          },
        };
      }
    }

    // 2b. Notebook Topics list drilled into a parent topic: swipe back steps up one level.
    if (state.activeMode === 'notebook' && dir === -1 && state.sidebarScopeSlug && typeof popSidebarScope === 'function') {
      const curParent = (state.book?.entries || []).find((e) => e.slug === state.sidebarScopeSlug);
      const grandParent = curParent?.parent_slug
        ? (state.book?.entries || []).find((e) => e.slug === curParent.parent_slug)
        : null;
      const targetName = grandParent ? truncateLabel(grandParent.title, 18) : 'All Topics';
      return {
        label: `${arrow(false)} ${targetName}`,
        run: () => {
          popSidebarScope();
          animateElementSlide(document.querySelector('#mode-notebook .topics-sidebar'), visualDir);
        },
      };
    }

    // 3. Viewer Feed article open (non-fullscreen): swipe back returns to the Feed list.
    if (state.activeMode === 'viewer' && dir === -1) {
      const feedStage = document.getElementById('viewerFeedStage');
      const backBtn = document.getElementById('feedArticleBackBtn');
      if (feedStage && !feedStage.hidden && backBtn) {
        return {
          label: `${arrow(false)} Feed`,
          run: () => backBtn.click(),
        };
      }
    }

    // 4. Primary Navigation Rail pages (automatically skips hidden author-only tabs in Read-Only mode).
    const modes = getVisibleModes();
    const curIdx = modes.indexOf(state.activeMode);
    if (curIdx === -1) return null;
    const nextMode = modes[curIdx + dir];
    if (!nextMode || typeof switchMode !== 'function') return null;

    const baseLabel = MODE_LABELS[nextMode] || nextMode;
    return {
      label: dir > 0 ? `${baseLabel} ${arrow(true)}` : `${arrow(false)} ${baseLabel}`,
      run: () => {
        switchMode(nextMode);
        const viewEl = document.getElementById(`mode-${nextMode}`);
        animateElementSlide(viewEl, visualDir);
      },
    };
  }

  function attachSwipeListeners(doc) {
    if (!doc || attachedDocs.has(doc)) return;
    attachedDocs.add(doc);

    let tracking = false;
    let axis = null; // null | 'horizontal' | 'vertical'
    let startX = 0;
    let startY = 0;
    let lastX = 0;
    let startTime = 0;
    let wasReady = false;

    const reset = () => {
      tracking = false;
      axis = null;
      wasReady = false;
      hidePill();
    };

    doc.addEventListener(
      'touchstart',
      (e) => {
        if (!e.touches || e.touches.length !== 1) {
          reset();
          return;
        }
        if (hasBlockingOverlay() || hasActiveSelection(doc)) return;

        const touch = e.touches[0];
        const viewW = doc.defaultView?.innerWidth || window.innerWidth || 0;
        // Leave outer edges untouched so Android's native system Back edge gesture works cleanly.
        if (touch.clientX < EDGE_MARGIN_PX || touch.clientX > viewW - EDGE_MARGIN_PX) return;
        if (isInsideHorizontalScroller(e.target, doc)) return;

        tracking = true;
        axis = null;
        startX = touch.clientX;
        startY = touch.clientY;
        lastX = touch.clientX;
        startTime = performance.now();
        wasReady = false;
      },
      { passive: true }
    );

    doc.addEventListener(
      'touchmove',
      (e) => {
        if (!tracking) return;
        if (!e.touches || e.touches.length !== 1) {
          reset();
          return;
        }
        const touch = e.touches[0];
        const dx = touch.clientX - startX;
        const dy = touch.clientY - startY;
        lastX = touch.clientX;

        if (!axis) {
          if (Math.hypot(dx, dy) < AXIS_LOCK_PX) return;
          if (Math.abs(dx) > Math.abs(dy) * AXIS_RATIO) {
            axis = 'horizontal';
          } else {
            axis = 'vertical';
            return;
          }
        }
        if (axis !== 'horizontal') return;

        const absDx = Math.abs(dx);
        if (absDx < PILL_SHOW_PX) {
          hidePill();
          wasReady = false;
          return;
        }

        // Visual direction: finger moves left (dx < 0) => revealing page to the right (+1).
        const visualDir = dx < 0 ? 1 : -1;
        const logicalDir = isRtl() ? -visualDir : visualDir;
        const action = resolveSwipeAction(logicalDir, visualDir);
        if (!action) {
          hidePill();
          wasReady = false;
          return;
        }

        const ready = absDx >= COMMIT_DIST_PX;
        if (ready && !wasReady) {
          wasReady = true;
          try {
            navigator.vibrate?.(8);
          } catch {}
        } else if (!ready) {
          wasReady = false;
        }
        showPill(action.label, visualDir, ready);
      },
      { passive: true }
    );

    doc.addEventListener(
      'touchend',
      (e) => {
        if (!tracking) return;
        const endTouch = e.changedTouches?.[0];
        const endX = endTouch ? endTouch.clientX : lastX;
        const dx = endX - startX;
        const elapsed = performance.now() - startTime;
        const wasHorizontal = axis === 'horizontal';
        reset();

        if (!wasHorizontal) return;
        if (hasBlockingOverlay() || hasActiveSelection(doc)) return;

        const absDx = Math.abs(dx);
        const committed = absDx >= COMMIT_DIST_PX || (absDx >= FLICK_DIST_PX && elapsed <= FLICK_MAX_MS);
        if (!committed) return;

        const visualDir = dx < 0 ? 1 : -1;
        const logicalDir = isRtl() ? -visualDir : visualDir;
        const action = resolveSwipeAction(logicalDir, visualDir);
        if (action) action.run();
      },
      { passive: true }
    );

    doc.addEventListener('touchcancel', reset, { passive: true });
  }

  attachSwipeListeners(document);
  window.__oruAttachSwipeGestures = attachSwipeListeners;
  return { attachSwipeListeners };
}
