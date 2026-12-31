// Topic Directory (Folders, Tree, Sort) + Chronological Stream (Date Dividers, Pinned Strip,
// Replies, Custom Waveform Voice Player, Instant Inline Edit, Undo Delete) + Tactile Composer
// (Live Waveform Voice Recorder, [[ Wiki Autocomplete, / Slash Menu, Multi-File Staging).

import { iconSvg } from './icons.js';
import {
  api,
  arrayBufferToBase64,
  buildMediaContextActions,
  escapeHtml,
  effectiveAt,
  formatCountdown,
  formatDateHeading,
  formatDuration,
  formatLocalDateTime,
  formatLocalTime,
  formatRelativeTime,
  hasRichMarkers,
  hydrateRichContent,
  isUpcoming,
  localDayKey,
  openLightbox,
  shareMediaFile,
  showConfirmDialog,
  showToast,
} from './api.js';
import {
  getActiveEntry,
  SLASH_COMMANDS,
  state,
} from './state.js';

let callbacks = {};
let activePopoverItems = [];
let popoverMode = null; // 'wiki' | 'slash' | null

export function initStreamAndComposer(cbs) {
  callbacks = cbs;

  document.getElementById('entrySearch').addEventListener('input', renderTopicsSidebar);
  const sortSel = document.getElementById('topicSortSelect');
  sortSel.value = state.topicSort;
  sortSel.addEventListener('change', (e) => {
    state.topicSort = e.target.value;
    localStorage.setItem('oru-studio-topic-sort', state.topicSort);
    renderTopicsSidebar();
  });

  const syncHierarchyBtns = () => {
    document.querySelectorAll('#topicHierarchySwitch .hier-btn').forEach((b) => {
      b.classList.toggle('active', b.dataset.hierarchy === state.topicHierarchy);
    });
  };
  syncHierarchyBtns();
  document.querySelectorAll('#topicHierarchySwitch .hier-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.topicHierarchy = btn.dataset.hierarchy === 'flat' ? 'flat' : 'nested';
      localStorage.setItem('oru-studio-topic-hierarchy', state.topicHierarchy);
      syncHierarchyBtns();
      renderTopicsSidebar();
    });
  });

  document.getElementById('showArchivedToggle').addEventListener('change', (e) => {
    state.showArchived = e.target.checked;
    renderTopicsSidebar();
  });

  document.getElementById('pinEntryBtn').addEventListener('click', async () => {
    if (!state.book || !state.entrySlug) return;
    await api(
      `/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}/pin`,
      { method: 'POST' }
    );
    await callbacks.reloadCurrentBook({ preserveScroll: true });
  });

  document.getElementById('quickViewBtn').addEventListener('click', () => callbacks.switchMode('viewer'));

  // Sticky Pinned Banner cycles through pinned messages on click
  document.getElementById('pinnedBanner').addEventListener('click', () => {
    const entry = getActiveEntry();
    const pinned = entry?.pinned_messages?.length
      ? entry.pinned_messages
      : (entry?.messages || []).filter((m) => m.pinned);
    if (!pinned.length) return;
    state.pinnedCycleIdx = state.pinnedCycleIdx % pinned.length;
    scrollToMessage(pinned[state.pinnedCycleIdx].id);
    state.pinnedCycleIdx = (state.pinnedCycleIdx + 1) % pinned.length;
    updatePinnedBanner(entry);
  });

  // Reply clear
  document.getElementById('clearReplyBtn').addEventListener('click', () => setReplyTarget(null));

  // Composer submit
  document.getElementById('composerForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    await submitComposer();
  });

  const input = document.getElementById('composerInput');
  input.addEventListener('input', () => {
    autoResizeTextarea(input);
    detectComposerPopover(input);
  });

  input.addEventListener('keydown', (e) => {
    if (popoverMode && handlePopoverKeydown(e)) return;
    // Checked before the send shortcut so Ctrl+Shift+Enter never fires a note
    // when the send shortcut itself is Ctrl+Enter.
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && e.shiftKey) {
      e.preventDefault();
      openScheduleModal();
      return;
    }
    const isSend =
      state.sendShortcut === 'ctrl-enter'
        ? e.key === 'Enter' && (e.ctrlKey || e.metaKey)
        : e.key === 'Enter' && !e.shiftKey && !e.isComposing;
    if (isSend) {
      e.preventDefault();
      document.getElementById('composerForm').requestSubmit();
    }
  });

  const closeComposerTools = () => {
    const menu = document.getElementById('composerToolsMenu');
    if (menu) menu.hidden = true;
    document.getElementById('composerToolsBtn')?.setAttribute('aria-expanded', 'false');
  };
  const closeChatHeaderMore = () => {
    const menu = document.getElementById('chatHeaderMoreMenu');
    if (menu) menu.hidden = true;
    document.getElementById('chatHeaderMoreBtn')?.setAttribute('aria-expanded', 'false');
  };

  document.getElementById('composerToolsBtn')?.addEventListener('click', (ev) => {
    ev.stopPropagation();
    const menu = document.getElementById('composerToolsMenu');
    if (!menu) return;
    const willOpen = menu.hidden;
    const ep = document.getElementById('emojiPopover');
    if (ep) ep.hidden = true;
    menu.hidden = !willOpen;
    ev.currentTarget.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  });
  document.getElementById('composerToolsMenu')?.addEventListener('click', (ev) => {
    if (ev.target.closest('.composer-menu-item')) {
      setTimeout(closeComposerTools, 0);
    }
  });
  document.getElementById('composerOpenTextMakerBtn')?.addEventListener('click', () => {
    closeComposerTools();
    document.getElementById('textMakerModeBtn')?.click();
  });
  document.getElementById('desktopScheduleShortcutBtn')?.addEventListener('click', () => openScheduleModal());

  document.getElementById('chatHeaderMoreBtn')?.addEventListener('click', (ev) => {
    ev.stopPropagation();
    const menu = document.getElementById('chatHeaderMoreMenu');
    if (!menu) return;
    const willOpen = menu.hidden;
    menu.hidden = !willOpen;
    ev.currentTarget.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  });
  document.querySelectorAll('#chatHeaderMoreMenu [data-chat-action]').forEach((item) => {
    item.addEventListener('click', () => {
      const targetId = item.dataset.chatAction;
      closeChatHeaderMore();
      if (targetId) document.getElementById(targetId)?.click();
    });
  });

  document.addEventListener('click', (ev) => {
    if (!ev.target.closest('#composerToolsMenu') && !ev.target.closest('#composerToolsBtn')) {
      closeComposerTools();
    }
    if (!ev.target.closest('.chat-header-more-wrap')) {
      closeChatHeaderMore();
    }
  });

  document.getElementById('scheduleBtn').addEventListener('click', () => {
    closeComposerTools();
    openScheduleModal();
  });
  initScheduleModal();
  initEmojiPicker();

  // Clipboard image paste
  input.addEventListener('paste', async (e) => {
    const items = e.clipboardData?.items;
    if (!items || !state.book) return;
    for (const item of items) {
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const file = item.getAsFile();
        if (file) {
          const ext = (file.type.split('/')[1] || 'png').replace('jpeg', 'jpg');
          const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
          await uploadAndStageFile(`paste-${ts}.${ext}`, file, 'image');
        }
      }
    }
  });

  // Drag & drop files directly onto stream
  const streamEl = document.getElementById('messageStream');
  streamEl.addEventListener('dragover', (e) => {
    e.preventDefault();
    streamEl.classList.add('drag-over');
  });
  streamEl.addEventListener('dragleave', () => streamEl.classList.remove('drag-over'));
  streamEl.addEventListener('drop', async (e) => {
    e.preventDefault();
    streamEl.classList.remove('drag-over');
    if (!state.book || !e.dataTransfer?.files?.length) return;
    for (const file of e.dataTransfer.files) {
      await uploadAndStageFile(file.name, file, 'file');
    }
  });

  // File & mobile voice inputs
  document.getElementById('attachMediaInput').addEventListener('change', async (ev) => {
    const files = Array.from(ev.target.files || []);
    if (!files.length || !state.book) return;
    for (const f of files) {
      await uploadAndStageFile(f.name, f, 'file');
    }
    ev.target.value = '';
  });

  document.getElementById('mobileVoiceCapture').addEventListener('change', async (ev) => {
    const file = ev.target.files?.[0];
    if (!file || !state.book) return;
    const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const ext = (file.name.split('.').pop() || 'm4a').toLowerCase();
    await uploadAndStageFile(`voice-${ts}.${ext}`, file, 'voice');
    ev.target.value = '';
  });

  // Live Waveform Voice Recorder controls
  document.getElementById('recordVoiceBtn').addEventListener('click', startVoiceRecording);
  document.getElementById('recPauseBtn').addEventListener('click', togglePauseRecording);
  document.getElementById('recDiscardBtn').addEventListener('click', () => stopVoiceRecording(true));
  document.getElementById('recStopBtn').addEventListener('click', () => stopVoiceRecording(false));
}

function autoResizeTextarea(ta) {
  ta.style.height = 'auto';
  ta.style.height = `${Math.min(ta.scrollHeight, 176)}px`;
}

export function renderFolderTabs() {
  const bar = document.getElementById('folderTabs');
  if (!bar || !state.book) return;
  const metaFolders = state.book.meta.folders?.length
    ? state.book.meta.folders
    : ['Journal', 'Projects', 'Ideas'];
  const discovered = new Set(metaFolders);
  for (const e of state.book.entries || []) {
    if (e.folder) discovered.add(e.folder);
  }
  const tabs = ['All', 'Pinned', ...Array.from(discovered)];
  if (!tabs.includes(state.activeFolder)) state.activeFolder = 'All';

  bar.innerHTML = '';
  for (const name of tabs) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `folder-tab ${state.activeFolder === name ? 'active' : ''}`;
    btn.textContent = name === 'Pinned' ? '📌 Pinned' : name;
    btn.addEventListener('click', () => {
      state.activeFolder = name;
      state.sidebarScopeSlug = null;
      renderFolderTabs();
      renderTopicsSidebar();
    });
    bar.appendChild(btn);
  }
}

function sortTopicList(items) {
  return [...items].sort((a, b) => {
    const pinDiff = Number(Boolean(b.pinned)) - Number(Boolean(a.pinned));
    if (pinDiff !== 0) return pinDiff;
    if (state.topicSort === 'alpha') {
      return (a.title || '').localeCompare(b.title || '');
    }
    return String(b.updated_at || '').localeCompare(String(a.updated_at || ''));
  });
}

function buildTopicCard(e, opts = {}) {
  const {
    childCount = 0,
    descendantCount = 0,
    parentTitle = null,
    canDrill = false,
    isScopedParent = false,
    showFolderPill = false,
  } = opts;

  const preview = typeof e.last_preview === 'string'
    ? e.last_preview
    : (() => {
        const last = e.messages?.[e.messages.length - 1];
        return last
          ? last.kind === 'voice'
            ? `🎙️ Voice${last.body ? ': ' + last.body : ''}`
            : last.media_name
              ? `📎 ${last.media_name}${last.body ? ' · ' + last.body : ''}`
              : last.body || 'Empty note'
          : 'No notes yet';
      })();
  const msgCount = typeof e.message_count === 'number' ? e.message_count : (e.messages?.length || 0);

  const card = document.createElement('div');
  card.className = `topic-card ${state.entrySlug === e.slug ? 'active' : ''} ${isScopedParent ? 'sidebar-scope-parent' : ''}`;
  const avatarBg = e.color ? `${e.color}26` : 'var(--surface-2)';
  const avatarBorder = e.color ? `${e.color}66` : 'var(--border)';

  const subPillText = descendantCount > childCount
    ? `↳ ${childCount} · ${descendantCount}`
    : `↳ ${childCount}`;

  // Avoid noisy redundant folder pill when the folder name already matches the topic title.
  const normFolder = (e.folder || '').trim();
  const normTitle = (e.title || '').trim();
  const displayFolderPill =
    showFolderPill &&
    normFolder &&
    normFolder.toLowerCase() !== normTitle.toLowerCase();

  const pills = [];
  if (isScopedParent) {
    pills.push('<span class="topic-pill topic-pill-accent">Parent</span>');
  }
  if (parentTitle) {
    pills.push(`<span class="topic-pill" title="Child of ${escapeHtml(parentTitle)}">↳ ${escapeHtml(parentTitle)}</span>`);
  }
  if (!isScopedParent && childCount > 0) {
    pills.push(
      `<span class="topic-pill topic-pill-sub" title="${childCount} direct sub-topic(s)${descendantCount > childCount ? `, ${descendantCount} total` : ''}">${subPillText}</span>`
    );
  }
  if (displayFolderPill) {
    pills.push(`<span class="topic-pill topic-pill-folder">${escapeHtml(normFolder)}</span>`);
  }
  if (e.archived) {
    pills.push('<span class="topic-pill">Archived</span>');
  }

  card.innerHTML = `
    <div class="topic-avatar" style="background:${avatarBg};border-color:${avatarBorder};">${escapeHtml(e.icon || '📓')}</div>
    <div class="topic-info">
      <div class="topic-top">
        <span class="topic-title" dir="auto">${e.pinned ? '📌 ' : ''}${escapeHtml(e.title)}</span>
        <span class="topic-time">${escapeHtml(formatRelativeTime(e.updated_at))}</span>
      </div>
      <div class="topic-mid">
        <span class="topic-preview" dir="auto">${escapeHtml(preview.replace(/\s+/g, ' ').slice(0, 72))}</span>
        <span class="topic-count" title="${msgCount} note(s)">${msgCount}</span>
      </div>
      ${pills.length ? `<div class="topic-badges">${pills.join('')}</div>` : ''}
    </div>
    <div class="topic-right-actions">
      <button type="button" class="topic-menu-btn" title="Topic options" aria-label="Topic options">⋯</button>
      ${canDrill ? '<span class="topic-drill-chevron" aria-hidden="true">›</span>' : ''}
    </div>
  `;

  card.addEventListener('click', (ev) => {
    if (ev.target.closest('.topic-menu-btn')) return;
    if (canDrill) {
      // Telegram Forum Group UX: clicking a parent topic opens it pinned at the top of the sidebar
      // (showing 1 level of direct children below) while displaying its notes in the chat pane.
      state.sidebarScopeSlug = e.slug;
      callbacks.selectEntry(e.slug, { openMobileChat: false });
      renderTopicsSidebar();
      const entriesList = document.getElementById('entriesList');
      if (entriesList) entriesList.scrollTop = 0;
      return;
    }
    callbacks.selectEntry(e.slug, { openMobileChat: true });
  });

  const openMenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    const menuItems = [
      {
        label: '↳ Add Child Topic',
        onClick: () =>
          callbacks.openTopicModal(null, {
            defaultParentSlug: e.slug,
            defaultFolder: e.folder || '',
            defaultLocale: e.locale || state.book?.meta?.default_locale || 'en',
          }),
      },
    ];
    if (childCount > 0 && state.sidebarScopeSlug !== e.slug) {
      menuItems.push({
        label: `📂 Open Sub-topics (${childCount})`,
        onClick: () => {
          state.sidebarScopeSlug = e.slug;
          renderTopicsSidebar();
        },
      });
    }
    menuItems.push(
      { label: '✎ Edit Topic Settings', onClick: () => callbacks.openTopicModal(e) },
      {
        label: e.pinned ? '📌 Unpin Topic' : '📌 Pin to Top',
        onClick: async () => {
          await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(e.slug)}/pin`, { method: 'POST' });
          await callbacks.reloadCurrentBook({ preserveScroll: true });
        },
      },
      {
        label: e.archived ? '📤 Unarchive Topic' : '📦 Archive Topic',
        onClick: async () => {
          await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(e.slug)}/meta`, {
            method: 'PUT',
            body: JSON.stringify({ archived: !e.archived }),
          });
          await callbacks.reloadCurrentBook({ preserveScroll: true });
          showToast(e.archived ? 'Topic restored from archive' : 'Topic archived');
        },
      },
      {
        label: '🤖 Copy for AI (Markdown)',
        onClick: async () => {
          const res = await fetch(`/api/books/${encodeURIComponent(state.book.meta.slug)}/ai-export?entry=${encodeURIComponent(e.slug)}`);
          await navigator.clipboard?.writeText(await res.text());
          showToast(`Copied "${e.title}" Markdown`);
        },
      },
      {
        label: '🗑 Delete Topic',
        danger: true,
        onClick: async () => {
          const ok = await showConfirmDialog('Delete Topic?', `Delete "${e.title}" and all ${msgCount} notes? Child topics will be promoted automatically.`, 'Delete', true);
          if (!ok) return;
          await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(e.slug)}`, { method: 'DELETE' });
          if (state.entrySlug === e.slug) state.entrySlug = null;
          if (state.sidebarScopeSlug === e.slug) state.sidebarScopeSlug = e.parent_slug || null;
          await callbacks.reloadCurrentBook();
          showToast('Topic deleted');
        },
      }
    );
    callbacks.showContextMenu(ev.clientX, ev.clientY, menuItems);
  };

  card.querySelector('.topic-menu-btn').addEventListener('click', openMenu);
  card.addEventListener('contextmenu', openMenu);
  return card;
}

export function renderTopicsSidebar() {
  const list = document.getElementById('entriesList');
  if (!list || !state.book) return;
  const q = (document.getElementById('entrySearch').value || '').trim().toLowerCase();
  const allEntries = state.book.entries || [];
  const allBySlug = new Map(allEntries.map((e) => [e.slug, e]));

  // Drop stale scope if the scoped parent was deleted or doesn't exist in this book.
  if (state.sidebarScopeSlug && !allBySlug.has(state.sidebarScopeSlug)) {
    state.sidebarScopeSlug = null;
  }

  // Visible pool respecting Archived toggle (used for parent/child relationships)
  const visibleAll = allEntries.filter((e) => state.showArchived || !e.archived);
  const visibleAllBySlug = new Map(visibleAll.map((e) => [e.slug, e]));
  const allChildrenMap = new Map();
  for (const e of visibleAll) {
    if (e.parent_slug && e.parent_slug !== e.slug && visibleAllBySlug.has(e.parent_slug)) {
      if (!allChildrenMap.has(e.parent_slug)) allChildrenMap.set(e.parent_slug, []);
      allChildrenMap.get(e.parent_slug).push(e);
    }
  }

  const collectDescendants = (parentSlug) => {
    const out = [];
    const seen = new Set([parentSlug]);
    const queue = [...(allChildrenMap.get(parentSlug) || [])];
    while (queue.length) {
      const cur = queue.shift();
      if (seen.has(cur.slug)) continue;
      seen.add(cur.slug);
      out.push(cur);
      for (const nxt of allChildrenMap.get(cur.slug) || []) {
        if (!seen.has(nxt.slug)) queue.push(nxt);
      }
    }
    return out;
  };

  const matchesQuery = (e) => {
    if (!q) return true;
    return (
      (e.title || '').toLowerCase().includes(q) ||
      (e.folder || '').toLowerCase().includes(q) ||
      (e.tags || []).some((t) => t.toLowerCase().includes(q))
    );
  };

  // ── CASE A: SCOPED INSIDE A PARENT TOPIC (TELEGRAM FORUM-GROUP DRILL-DOWN) ──
  if (state.sidebarScopeSlug) {
    const parent = allBySlug.get(state.sidebarScopeSlug);
    list.innerHTML = '';
    const frag = document.createDocumentFragment();

    // Scoped Parent Header (Back button + Ancestor Breadcrumbs + Parent Topic Card + "+ Sub")
    const scopeBar = document.createElement('div');
    scopeBar.className = 'sidebar-scope-bar';

    const navRow = document.createElement('div');
    navRow.className = 'sidebar-scope-nav';

    const backBtn = document.createElement('button');
    backBtn.type = 'button';
    backBtn.className = 'sidebar-scope-back';
    const upParent = parent.parent_slug ? allBySlug.get(parent.parent_slug) : null;
    backBtn.textContent = upParent ? `← ${upParent.title}` : '← All Topics';
    backBtn.addEventListener('click', () => {
      state.sidebarScopeSlug = upParent ? upParent.slug : null;
      renderTopicsSidebar();
      list.scrollTop = 0;
    });
    navRow.appendChild(backBtn);

    const addSubBtn = document.createElement('button');
    addSubBtn.type = 'button';
    addSubBtn.className = 'ghost-btn compact-btn';
    addSubBtn.textContent = '+ Sub';
    addSubBtn.title = `Create Child Topic inside "${parent.title}"`;
    addSubBtn.addEventListener('click', () =>
      callbacks.openTopicModal(null, {
        defaultParentSlug: parent.slug,
        defaultFolder: parent.folder || '',
        defaultLocale: parent.locale || state.book?.meta?.default_locale || 'en',
      })
    );
    navRow.appendChild(addSubBtn);
    scopeBar.appendChild(navRow);

    // Ancestor breadcrumbs when nested 2+ levels deep
    const ancestors = [];
    const ancSeen = new Set([parent.slug]);
    let curAnc = parent.parent_slug;
    while (curAnc && allBySlug.has(curAnc) && !ancSeen.has(curAnc)) {
      ancSeen.add(curAnc);
      const node = allBySlug.get(curAnc);
      ancestors.unshift(node);
      curAnc = node.parent_slug;
    }
    if (ancestors.length) {
      const crumbs = document.createElement('div');
      crumbs.className = 'sidebar-scope-crumbs';
      const rootBtn = document.createElement('button');
      rootBtn.type = 'button';
      rootBtn.textContent = 'All';
      rootBtn.addEventListener('click', () => {
        state.sidebarScopeSlug = null;
        renderTopicsSidebar();
      });
      crumbs.appendChild(rootBtn);
      for (const anc of ancestors) {
        const sep = document.createElement('span');
        sep.textContent = '›';
        crumbs.appendChild(sep);
        const b = document.createElement('button');
        b.type = 'button';
        b.textContent = anc.title;
        b.addEventListener('click', () => {
          state.sidebarScopeSlug = anc.slug;
          renderTopicsSidebar();
        });
        crumbs.appendChild(b);
      }
      scopeBar.appendChild(crumbs);
    }

    frag.appendChild(scopeBar);

    // Parent topic card itself as the topmost scrollable entry (clickable to read/write in the parent topic)
    frag.appendChild(
      buildTopicCard(parent, {
        isScopedParent: true,
        canDrill: false,
      })
    );

    const directChildren = allChildrenMap.get(parent.slug) || [];
    const allDescendants = collectDescendants(parent.slug);
    const showAllFlat = state.topicHierarchy === 'flat' || Boolean(q);
    const items = sortTopicList((showAllFlat ? allDescendants : directChildren).filter(matchesQuery));

    const secLabel = document.createElement('div');
    secLabel.className = 'scope-section-label';
    secLabel.innerHTML = showAllFlat
      ? `<span>${q ? 'Matching Sub-topics' : 'All Sub-topics (Flat)'}</span><span>${items.length}</span>`
      : `<span>Sub-topics (1 level)</span><span>${items.length}${allDescendants.length > directChildren.length ? ` · ${allDescendants.length} total` : ''}</span>`;
    frag.appendChild(secLabel);

    if (!items.length) {
      const empty = document.createElement('div');
      empty.className = 'muted';
      empty.style.cssText = 'padding:1rem 0.6rem;text-align:center;font-size:0.8rem;';
      empty.innerHTML = q
        ? 'No matching sub-topics inside this parent.'
        : 'No sub-topics here yet. Click <strong>+ Sub</strong> above to create one.';
      frag.appendChild(empty);
    } else {
      for (const child of items) {
        const grandChildren = allChildrenMap.get(child.slug) || [];
        const grandDescendants = grandChildren.length ? collectDescendants(child.slug).length : 0;
        const directParentTitle =
          showAllFlat && child.parent_slug && child.parent_slug !== parent.slug
            ? allBySlug.get(child.parent_slug)?.title || null
            : null;
        frag.appendChild(
          buildTopicCard(child, {
            childCount: grandChildren.length,
            descendantCount: grandDescendants,
            parentTitle: directParentTitle,
            canDrill: !showAllFlat && grandChildren.length > 0,
            showFolderPill: false,
          })
        );
      }
    }

    list.appendChild(frag);
    return;
  }

  // ── CASE B: ROOT LEVEL (ALL TOPICS OR SELECTED FOLDER TAB) ──────────────────
  const baseVisible = visibleAll.filter((e) => {
    if (state.activeFolder === 'Pinned' && !e.pinned) return false;
    if (
      state.activeFolder !== 'All' &&
      state.activeFolder !== 'Pinned' &&
      (e.folder || '') !== state.activeFolder
    ) {
      return false;
    }
    return true;
  });

  // Flat mode OR active search query -> clean flat list across all topics & sub-topics!
  if (state.topicHierarchy === 'flat' || q) {
    const flatItems = sortTopicList(baseVisible.filter(matchesQuery));
    list.innerHTML = '';
    if (!flatItems.length) {
      list.innerHTML = `<div class="muted" style="padding:1.2rem;text-align:center;">No topics in "${escapeHtml(state.activeFolder)}". Click <strong>+ Topic</strong> to start one.</div>`;
      return;
    }
    const frag = document.createDocumentFragment();
    for (const e of flatItems) {
      const parentTitle = e.parent_slug ? allBySlug.get(e.parent_slug)?.title || null : null;
      const kids = allChildrenMap.get(e.slug) || [];
      frag.appendChild(
        buildTopicCard(e, {
          childCount: kids.length,
          descendantCount: kids.length ? collectDescendants(e.slug).length : 0,
          parentTitle,
          canDrill: false,
          showFolderPill: true,
        })
      );
    }
    list.appendChild(frag);
    return;
  }

  // Tree mode at Root Level: show ONLY top-level (root) topics (never flood the sidebar with deep sub-trees!).
  // Clicking any parent topic opens it in the sidebar with 1 level of direct children (Telegram Forum Group UX).
  const baseBySlug = new Map(baseVisible.map((e) => [e.slug, e]));
  const roots = sortTopicList(
    baseVisible.filter((e) => !e.parent_slug || e.parent_slug === e.slug || !baseBySlug.has(e.parent_slug))
  );

  list.innerHTML = '';
  if (!roots.length) {
    list.innerHTML = `<div class="muted" style="padding:1.2rem;text-align:center;">No topics in "${escapeHtml(state.activeFolder)}". Click <strong>+ Topic</strong> to start one.</div>`;
    return;
  }

  const frag = document.createDocumentFragment();
  const showFolderTag = state.activeFolder === 'All';

  for (const r of roots) {
    const directKids = allChildrenMap.get(r.slug) || [];
    const totalDesc = directKids.length ? collectDescendants(r.slug).length : 0;
    frag.appendChild(
      buildTopicCard(r, {
        childCount: directKids.length,
        descendantCount: totalDesc,
        canDrill: directKids.length > 0,
        showFolderPill: showFolderTag,
      })
    );
  }

  list.appendChild(frag);
}

/** Compact chip at the top of a topic that jumps to its queued notes. */
function buildUpcomingJumpBar(count) {
  const bar = document.createElement('div');
  bar.className = 'upcoming-jumpbar';
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'chip-btn';
  btn.textContent = `⏳ ${count} Upcoming Scheduled`;
  btn.addEventListener('click', () => {
    document.getElementById('upcomingSection')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  });
  bar.appendChild(btn);
  return bar;
}

/** Section header introducing the queued notes at the forward end of the stream. */
function buildUpcomingDivider(dayKey) {
  const div = document.createElement('div');
  div.id = 'upcomingSection';
  div.className = 'date-divider upcoming-divider';
  div.innerHTML = `<span>⏳ Upcoming Scheduled${dayKey ? ` · ${escapeHtml(formatDateHeading(dayKey))}` : ''}</span>`;
  return div;
}

export function updatePinnedBanner(entry) {
  const banner = document.getElementById('pinnedBanner');
  const pinned = entry?.pinned_messages?.length
    ? entry.pinned_messages
    : (entry?.messages || []).filter((m) => m.pinned);
  if (!pinned.length) {
    banner.hidden = true;
    return;
  }
  const idx = state.pinnedCycleIdx % pinned.length;
  const cur = pinned[idx];
  banner.hidden = false;
  document.getElementById('pinnedBannerText').textContent = (cur.body || cur.media_name || 'Pinned note').replace(/\s+/g, ' ').slice(0, 120);
  document.getElementById('pinnedBannerCount').textContent = pinned.length > 1 ? `${idx + 1} / ${pinned.length}` : 'Jump';
}

const STREAM_PAGE_SIZE = 60;
let activeMediaEl = null;
let loadOlderObserver = null;
let loadingOlder = false;

function pauseOtherMedia(exceptEl) {
  if (activeMediaEl && activeMediaEl !== exceptEl) {
    try { activeMediaEl.pause(); } catch {}
  }
  activeMediaEl = exceptEl;
}

export async function scrollToMessage(msgId) {
  let el = document.querySelector(`#messageStream .bubble[data-msg-id="${CSS.escape(msgId)}"]`);
  if (!el && callbacks.refreshActiveEntry) {
    await callbacks.refreshActiveEntry({ around: msgId, preserveScroll: true });
    el = document.querySelector(`#messageStream .bubble[data-msg-id="${CSS.escape(msgId)}"]`);
  }
  if (!el) return;
  el.scrollIntoView({ behavior: 'smooth', block: 'center' });
  el.classList.add('flash-highlight');
  setTimeout(() => el.classList.remove('flash-highlight'), 1500);
}

function buildVoicePlayer(src, name, durationMs, bookSlug = null, filename = null) {
  const wrap = document.createElement('div');
  wrap.className = 'voice-card';
  const audio = document.createElement('audio');
  // Never preload hundreds of voice memos on topic open — attach src lazily on first Play!
  audio.preload = 'none';
  let srcAttached = false;

  // Deterministic pseudo-waveform rendered as a single compact SVG (1 DOM node instead of 32 spans!)
  let seed = 0;
  for (let i = 0; i < name.length; i++) seed = (seed * 31 + name.charCodeAt(i)) >>> 0;
  const barRects = [];
  for (let i = 0; i < 32; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const h = Math.max(4, Math.round((22 + (seed % 78)) * 0.22));
    const y = Math.round((24 - h) / 2);
    barRects.push(`<rect x="${i * 4}" y="${y}" width="2.4" height="${h}" rx="1.2"/>`);
  }

  wrap.innerHTML = `
    <button type="button" class="voice-play-btn" title="Play / Pause">▶</button>
    <div class="voice-wave-col">
      <svg class="voice-wave-svg" viewBox="0 0 128 24" preserveAspectRatio="none" aria-hidden="true">${barRects.join('')}</svg>
      <div class="voice-meta-row">
        <span class="voice-time">${durationMs ? formatDuration(durationMs / 1000) : '0:00'} · ${escapeHtml(name)}</span>
        <button type="button" class="voice-speed-pill">1x</button>
      </div>
    </div>
  `;

  const playBtn = wrap.querySelector('.voice-play-btn');
  const waveEl = wrap.querySelector('.voice-wave-svg');
  const barNodes = Array.from(waveEl.querySelectorAll('rect'));
  const timeEl = wrap.querySelector('.voice-time');
  const speedBtn = wrap.querySelector('.voice-speed-pill');
  const speeds = [1, 1.25, 1.5, 2];
  let speedIdx = 0;

  const ensureSrc = () => {
    if (!srcAttached) {
      audio.src = src;
      srcAttached = true;
    }
  };

  playBtn.addEventListener('click', (ev) => {
    ev.stopPropagation();
    if (audio.paused) {
      pauseOtherMedia(audio);
      ensureSrc();
      playBtn.textContent = '⏳';
      const p = audio.play();
      if (p && typeof p.catch === 'function') {
        p.catch((err) => {
          playBtn.textContent = '▶';
          console.error('Oru Studio: audio play failed', src, err);
          showToast(`Could not play audio (${err?.message || 'unsupported format'})`);
          audio.controls = true;
          audio.style.width = '100%';
          audio.style.marginTop = '0.35rem';
        });
      }
    } else {
      audio.pause();
    }
  });
  audio.addEventListener('playing', () => { playBtn.textContent = '⏸'; });
  audio.addEventListener('play', () => {
    if (audio.readyState >= 2) playBtn.textContent = '⏸';
  });
  audio.addEventListener('waiting', () => { if (!audio.paused) playBtn.textContent = '⏳'; });
  audio.addEventListener('pause', () => { playBtn.textContent = '▶'; });
  audio.addEventListener('ended', () => {
    playBtn.textContent = '▶';
    if (activeMediaEl === audio) activeMediaEl = null;
    barNodes.forEach((r) => r.classList.remove('played'));
  });
  audio.addEventListener('error', () => {
    playBtn.textContent = '▶';
    const code = audio.error?.code;
    console.error('Oru Studio: audio element error', code, src);
    showToast(`Audio load error${code ? ` (code ${code})` : ''} — try native controls`);
    audio.controls = true;
    audio.style.width = '100%';
    audio.style.marginTop = '0.35rem';
  });
  audio.addEventListener('loadedmetadata', () => {
    if (Number.isFinite(audio.duration) && audio.duration > 0) {
      timeEl.textContent = `${formatDuration(audio.duration)} · ${name}`;
    }
  });
  audio.addEventListener('timeupdate', () => {
    const dur = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : (durationMs || 1000) / 1000;
    const ratio = Math.min(1, audio.currentTime / dur);
    const playedCount = Math.round(ratio * barNodes.length);
    barNodes.forEach((r, i) => r.classList.toggle('played', i < playedCount));
    timeEl.textContent = `${formatDuration(audio.currentTime)} / ${formatDuration(dur)} · ${name}`;
  });
  waveEl.addEventListener('click', (ev) => {
    ev.stopPropagation();
    ensureSrc();
    if (!Number.isFinite(audio.duration) || audio.duration <= 0) return;
    const rect = waveEl.getBoundingClientRect();
    const frac = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
    audio.currentTime = frac * audio.duration;
  });
  speedBtn.addEventListener('click', (ev) => {
    ev.stopPropagation();
    speedIdx = (speedIdx + 1) % speeds.length;
    audio.playbackRate = speeds[speedIdx];
    speedBtn.textContent = `${speeds[speedIdx]}x`;
  });

  if (bookSlug && filename) {
    const shareBtn = document.createElement('button');
    shareBtn.type = 'button';
    shareBtn.className = 'voice-speed-btn';
    shareBtn.title = 'Share voice memo to TTS or external app (right-click for more)';
    shareBtn.setAttribute('aria-label', `Share ${name}`);
    shareBtn.textContent = '📤';
    shareBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      void shareMediaFile(bookSlug, filename, name);
    });
    wrap.appendChild(shareBtn);
  }

  wrap.appendChild(audio);
  return wrap;
}

/** Lightweight click-to-mount video card with cached poster thumbnail and optional OS external player. */
function buildVideoFacade(bookSlug, filename, src, label) {
  const card = document.createElement('div');
  card.className = 'video-facade';
  const isDesktop = !window.OruAndroid?.isAndroid?.();

  const poster = document.createElement('img');
  poster.className = 'video-poster';
  poster.src = `${src}?thumb=1&w=480`;
  poster.alt = label;
  poster.loading = 'lazy';
  poster.decoding = 'async';
  poster.addEventListener('error', () => { poster.remove(); });
  card.appendChild(poster);

  const playBtn = document.createElement('button');
  playBtn.type = 'button';
  playBtn.className = 'video-play-overlay';
  playBtn.title = 'Play video';
  playBtn.textContent = '▶';
  card.appendChild(playBtn);

  const bar = document.createElement('div');
  bar.className = 'video-facade-bar';
  bar.innerHTML = `<span class="video-facade-name" title="${escapeHtml(label)}">🎬 ${escapeHtml(label)}</span>`;
  if (isDesktop) {
    const extBtn = document.createElement('button');
    extBtn.type = 'button';
    extBtn.className = 'video-ext-btn';
    extBtn.title = 'Open in system media player';
    extBtn.textContent = '↗ Player';
    extBtn.addEventListener('click', async (ev) => {
      ev.stopPropagation();
      try {
        await api(`/api/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}/open-external`, { method: 'POST' });
      } catch (err) {
        showToast(err.message);
      }
    });
    bar.appendChild(extBtn);
  }
  card.appendChild(bar);

  const mountVideo = (ev) => {
    ev.stopPropagation();
    const vid = document.createElement('video');
    vid.className = 'bubble-media-video';
    vid.controls = true;
    vid.autoplay = true;
    vid.playsInline = true;
    vid.preload = 'auto';
    vid.src = src;
    vid.addEventListener('play', () => pauseOtherMedia(vid));
    pauseOtherMedia(vid);
    card.replaceWith(vid);
    vid.play().catch(() => {});
  };
  card.addEventListener('click', mountVideo);
  return card;
}

function renderMediaBlock(bookSlug, kind, mediaUrl, mediaName, durationMs) {
  const filename = mediaUrl.replace(/^media\//, '');
  const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
  const label = mediaName || filename;
  let node;
  if (kind === 'voice' || /\.(opus|mp3|m4a|ogg|oga|wav|flac|aac)$/i.test(filename)) {
    node = buildVoicePlayer(src, label, durationMs, bookSlug, filename);
  } else if (kind === 'image' || /\.(png|jpe?g|webp|gif|svg|avif)$/i.test(filename)) {
    const img = document.createElement('img');
    img.className = 'bubble-media-img';
    // Stream uses fast cached 640px thumbnail; Lightbox opens full-res original!
    img.src = /\.svg$/i.test(filename) ? src : `${src}?thumb=1&w=640`;
    img.alt = label;
    img.loading = 'lazy';
    img.decoding = 'async';
    img.addEventListener('click', (ev) => {
      ev.stopPropagation();
      openLightbox(src);
    });
    node = img;
  } else if (kind === 'video' || /\.(mp4|mov|webm|mkv)$/i.test(filename)) {
    node = buildVideoFacade(bookSlug, filename, src, label);
  } else {
    const pill = document.createElement('a');
    pill.className = 'staged-chip';
    pill.href = src;
    pill.download = label;
    pill.style.textDecoration = 'none';
    pill.textContent = `📎 ${label}`;
    node = pill;
  }
  node.addEventListener('contextmenu', (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    callbacks.showContextMenu?.(ev.clientX, ev.clientY, buildMediaContextActions(bookSlug, filename, label));
  });
  return node;
}

async function loadOlderMessagesFromServer(entry) {
  if (loadingOlder || !entry?.has_more_before || !entry.messages?.length || !state.book) return;
  loadingOlder = true;
  try {
    const firstId = entry.messages[0].id;
    const bookSlug = state.book.meta.slug;
    const qs = new URLSearchParams({ limit: String(STREAM_PAGE_SIZE), before: firstId });
    const older = await api(
      `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages?${qs}`
    );
    if (state.entrySlug !== entry.slug) return;
    entry.messages = [...(older.messages || []), ...entry.messages];
    entry.has_more_before = Boolean(older.has_more_before);
    entry.reply_previews = { ...(entry.reply_previews || {}), ...(older.reply_previews || {}) };
    await renderMessageStream(entry, { anchorBottom: true });
  } finally {
    loadingOlder = false;
  }
}

export async function renderMessageStream(entry, opts = {}) {
  const stream = document.getElementById('messageStream');
  const prevScroll = stream.scrollTop;
  const prevHeight = stream.scrollHeight;
  const bookSlug = state.book.meta.slug;
  const msgs = entry.messages || [];

  if (loadOlderObserver) {
    loadOlderObserver.disconnect();
    loadOlderObserver = null;
  }

  updatePinnedBanner(entry);

  if (!msgs.length) {
    stream.innerHTML = `<div class="empty-center"><div style="font-size:2rem;">${escapeHtml(entry.icon || '📓')}</div><p class="muted">No notes in <strong>${escapeHtml(entry.title)}</strong> yet. Type below, paste an image, or click 🎙️ to record a captioned voice memo.</p></div>`;
    return;
  }

  // Inline `body_html` arrives pre-rendered & cached from the backend page endpoint (0 extra round-trips!).
  let fallbackRendered = {};
  const needsRender = msgs.filter((m) => m.body && typeof m.body_html !== 'string');
  if (needsRender.length) {
    try {
      const res = await api(`/api/books/${encodeURIComponent(bookSlug)}/render-preview`, {
        method: 'POST',
        body: JSON.stringify({ items: needsRender.map((m) => ({ id: m.id, body: m.body || '' })) }),
      });
      fallbackRendered = res.items || {};
    } catch {
      fallbackRendered = {};
    }
  }

  const frag = document.createDocumentFragment();
  let sentinelEl = null;
  if (entry.has_more_before) {
    const remaining = Math.max(0, (entry.total_count || msgs.length) - msgs.length);
    const loadBar = document.createElement('div');
    loadBar.style.cssText = 'display:flex;justify-content:center;gap:0.5rem;padding:0.5rem 0 0.75rem;';
    const moreBtn = document.createElement('button');
    moreBtn.type = 'button';
    moreBtn.className = 'ghost-btn compact-btn';
    moreBtn.textContent = remaining > 0 ? `⬆ Load older notes (${remaining} more)` : '⬆ Load older notes';
    moreBtn.addEventListener('click', () => loadOlderMessagesFromServer(entry));
    loadBar.appendChild(moreBtn);
    sentinelEl = loadBar;
    frag.appendChild(loadBar);
  }

  const msgById = new Map(msgs.map((m) => [m.id, m]));
  const replyPreviews = entry.reply_previews || {};
  const nowMs = Date.now();
  const upcomingCount = typeof entry.upcoming_count === 'number'
    ? entry.upcoming_count
    : msgs.filter((m) => isUpcoming(m, nowMs)).length;
  let lastDate = '';
  let upcomingHeaderShown = false;

  if (upcomingCount) frag.appendChild(buildUpcomingJumpBar(upcomingCount));

  for (const msg of msgs) {
    const upcoming = isUpcoming(msg, nowMs);
    const dayKey = localDayKey(effectiveAt(msg));

    if (upcoming && !upcomingHeaderShown) {
      upcomingHeaderShown = true;
      frag.appendChild(buildUpcomingDivider(dayKey));
      lastDate = dayKey;
    } else if (dayKey && dayKey !== lastDate) {
      const div = document.createElement('div');
      div.className = 'date-divider';
      div.innerHTML = `<span>${escapeHtml(formatDateHeading(dayKey))}</span>`;
      frag.appendChild(div);
      lastDate = dayKey;
    }

    const el = document.createElement('article');
    el.className = `bubble ${msg.starred ? 'starred' : ''} ${upcoming ? 'upcoming' : ''}`;
    el.dataset.msgId = msg.id;
    if (state.editMode === 'textmaker' && state.tmMsgId === msg.id) {
      el.classList.add('tm-selected');
    }

    // Reply quote header
    if (msg.reply_to) {
      const orig = msgById.get(msg.reply_to);
      const quoteTxt = orig
        ? (orig.body || orig.media_name || 'Quoted note').slice(0, 95)
        : replyPreviews[msg.reply_to] || 'Quoted note';
      const rq = document.createElement('div');
      rq.className = 'bubble-reply';
      rq.innerHTML = `<span>↩</span><span>${escapeHtml(quoteTxt)}</span>`;
      rq.addEventListener('click', (ev) => {
        ev.stopPropagation();
        scrollToMessage(msg.reply_to);
      });
      el.appendChild(rq);
    }

    // Media & multi-attachments
    const allMedia = [];
    if (msg.media_url) {
      allMedia.push({ kind: msg.kind, url: msg.media_url, name: msg.media_name, dur: msg.audio_duration_ms });
    }
    for (const att of msg.attachments || []) {
      allMedia.push({ kind: att.kind, url: att.media_url, name: att.media_name, dur: null });
    }
    if (allMedia.length) {
      const mGrid = document.createElement('div');
      mGrid.className = 'bubble-media-grid';
      for (const m of allMedia) {
        mGrid.appendChild(renderMediaBlock(bookSlug, m.kind, m.url, m.name, m.dur));
      }
      el.appendChild(mGrid);
    }

    // Body (already pre-rendered by Rust cache!)
    const bodyEl = document.createElement('div');
    bodyEl.className = 'bubble-body rich-content';
    bodyEl.dir = 'auto';
    const preHtml = typeof msg.body_html === 'string' ? msg.body_html : fallbackRendered[msg.id];
    bodyEl.innerHTML = preHtml
      ? preHtml
      : msg.body
        ? `<p>${escapeHtml(msg.body)}</p>`
        : allMedia.length
          ? ''
          : '<p class="muted">(empty note)</p>';

    hydrateRichContent(bodyEl, {
      onWikiClick: (slug) => callbacks.jumpToTopic(slug),
      onChecklistToggle: async (chkIdx, checked) => {
        // Persist live checklist checkbox toggle directly into the message Markdown/MDX!
        let seen = 0;
        const updatedBody = (msg.body || '').replace(/\[[ xX]\]/g, (match) => {
          const out = seen === chkIdx ? (checked ? '[x]' : '[ ]') : match;
          seen += 1;
          return out;
        });
        if (updatedBody !== msg.body) {
          msg.body = updatedBody;
          await api(
            `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`,
            { method: 'PUT', body: JSON.stringify({ body: updatedBody }) }
          );
        }
      },
    });
    el.appendChild(bodyEl);

    // Footer + hover actions
    const foot = document.createElement('div');
    foot.className = 'bubble-foot';
    const badges = `${msg.pinned ? '📌 ' : ''}${msg.starred ? '⭐ ' : ''}`;
    const whenLabel = upcoming
      ? `⏳ ${escapeHtml(formatCountdown(msg.scheduled_for))}`
      : escapeHtml(formatRelativeTime(effectiveAt(msg)));
    const quickActions = upcoming
      ? `<button type="button" class="tiny-btn accent-text act-sendnow" title="Deliver this note immediately">⚡ Send Now</button>
         <button type="button" class="tiny-btn act-reschedule" title="Change date">🕒 Reschedule</button>`
      : '';
    foot.innerHTML = `
      <span>${badges}${whenLabel} · ${escapeHtml(msg.kind)}</span>
      <div class="bubble-actions">
        ${quickActions}
        <button type="button" class="tiny-btn act-reply" title="Reply / Quote">↩</button>
        <button type="button" class="tiny-btn act-star" title="Star / Bookmark">${msg.starred ? '★' : '☆'}</button>
        <button type="button" class="tiny-btn act-pin" title="Pin to topic top">📌</button>
        <button type="button" class="tiny-btn act-edit" title="Inline edit">✎</button>
        <button type="button" class="tiny-btn accent-text act-tm" title="Style with MDX in Text-Maker">✨</button>
        <button type="button" class="tiny-btn act-more" title="More actions">⋯</button>
      </div>
    `;
    el.appendChild(foot);

    // Click bubble in Text-Maker mode -> select in Text-Maker!
    el.addEventListener('click', (ev) => {
      if (ev.target.closest('button, a, audio, video, textarea, input, summary')) return;
      if (state.editMode === 'textmaker') {
        callbacks.openMessageInTextMaker(msg.id);
      }
    });

    // Double-click body in Instant mode -> fast inline edit
    bodyEl.addEventListener('dblclick', () => {
      if (state.editMode === 'instant') startInlineEdit(el, entry, msg);
    });

    foot.querySelector('.act-reply').addEventListener('click', (ev) => {
      ev.stopPropagation();
      setReplyTarget(msg);
      document.getElementById('composerInput')?.focus();
    });
    foot.querySelector('.act-star').addEventListener('click', async (ev) => {
      ev.stopPropagation();
      // Optimistic single-node update (0ms perceived latency, zero DOM wipe!)
      msg.starred = !msg.starred;
      el.classList.toggle('starred', msg.starred);
      ev.currentTarget.textContent = msg.starred ? '★' : '☆';
      const metaSpan = foot.querySelector('span');
      if (metaSpan) {
        const b = `${msg.pinned ? '📌 ' : ''}${msg.starred ? '⭐ ' : ''}`;
        metaSpan.textContent = `${b}${upcoming ? '⏳ ' + formatCountdown(msg.scheduled_for) : formatRelativeTime(effectiveAt(msg))} · ${msg.kind}`;
      }
      try {
        await api(
          `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}/star`,
          { method: 'POST' }
        );
      } catch (err) {
        msg.starred = !msg.starred;
        el.classList.toggle('starred', msg.starred);
        showToast(err.message);
      }
    });
    foot.querySelector('.act-pin').addEventListener('click', async (ev) => {
      ev.stopPropagation();
      // Optimistic single-node update + pinned banner refresh!
      msg.pinned = !msg.pinned;
      const metaSpan = foot.querySelector('span');
      if (metaSpan) {
        const b = `${msg.pinned ? '📌 ' : ''}${msg.starred ? '⭐ ' : ''}`;
        metaSpan.textContent = `${b}${upcoming ? '⏳ ' + formatCountdown(msg.scheduled_for) : formatRelativeTime(effectiveAt(msg))} · ${msg.kind}`;
      }
      if (Array.isArray(entry.pinned_messages)) {
        if (msg.pinned) {
          entry.pinned_messages.push({ id: msg.id, body: (msg.body || '').slice(0, 110), media_name: msg.media_name });
        } else {
          entry.pinned_messages = entry.pinned_messages.filter((p) => p.id !== msg.id);
        }
      }
      updatePinnedBanner(entry);
      try {
        await api(
          `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}/pin`,
          { method: 'POST' }
        );
      } catch (err) {
        await callbacks.refreshActiveEntry({ preserveScroll: true });
        showToast(err.message);
      }
    });
    foot.querySelector('.act-edit').addEventListener('click', (ev) => {
      ev.stopPropagation();
      startInlineEdit(el, entry, msg);
    });
    foot.querySelector('.act-tm').addEventListener('click', (ev) => {
      ev.stopPropagation();
      callbacks.openMessageInTextMaker(msg.id);
    });
    if (upcoming) {
      foot.querySelector('.act-sendnow').addEventListener('click', async (ev) => {
        ev.stopPropagation();
        await sendNowMessage(entry, msg);
      });
      foot.querySelector('.act-reschedule').addEventListener('click', (ev) => {
        ev.stopPropagation();
        openScheduleModal({ entry, msg });
      });
    }
    foot.querySelector('.act-more').addEventListener('click', (ev) => {
      ev.stopPropagation();
      callbacks.showContextMenu(ev.clientX, ev.clientY, [
        { label: '🕒 Change Date / Reschedule…', onClick: () => openScheduleModal({ entry, msg }) },
        ...(isUpcoming(msg)
          ? [{ label: '⚡ Send Now', onClick: () => sendNowMessage(entry, msg) }]
          : []),
        { label: '📦 Move to Another Topic...', onClick: () => callbacks.openMoveMessageModal(msg.id) },
        {
          label: '📋 Copy Markdown',
          onClick: async () => {
            await navigator.clipboard?.writeText(msg.body || '');
            showToast('Copied note Markdown');
          },
        },
        {
          label: '🗑 Delete Note',
          danger: true,
          onClick: () => deleteMessageWithUndo(entry, msg),
        },
      ]);
    });

    frag.appendChild(el);
  }

  stream.innerHTML = '';
  stream.appendChild(frag);

  if (opts.anchorBottom) {
    stream.scrollTop = prevScroll + (stream.scrollHeight - prevHeight);
  } else if (typeof opts.restoreScrollTop === 'number') {
    stream.scrollTop = opts.restoreScrollTop;
  } else {
    stream.scrollTop = opts.preserveScroll ? prevScroll : stream.scrollHeight;
  }

  // Seamless upward infinite scroll via IntersectionObserver (deferred 1 frame after scroll settles).
  if (sentinelEl && typeof IntersectionObserver !== 'undefined') {
    requestAnimationFrame(() => {
      if (!sentinelEl.isConnected) return;
      loadOlderObserver = new IntersectionObserver(
        (entries) => {
          if (entries.some((e) => e.isIntersecting)) {
            loadOlderMessagesFromServer(entry);
          }
        },
        { root: stream, rootMargin: '120px 0px 0px 0px' }
      );
      loadOlderObserver.observe(sentinelEl);
    });
  }
}

async function deleteMessageWithUndo(entry, msg) {
  const bookSlug = state.book.meta.slug;
  const deleted = structuredClone(msg);
  if (state.tmMsgId === msg.id) state.tmMsgId = null;
  await api(
    `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`,
    { method: 'DELETE' }
  );
  await callbacks.refreshActiveEntry({ preserveScroll: true });
  showToast('Note deleted', async () => {
    await api(
      `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages`,
      {
        method: 'POST',
        body: JSON.stringify({
          kind: deleted.kind || 'text',
          body: deleted.body || '',
          media_url: deleted.media_url || null,
          media_name: deleted.media_name || null,
          reply_to: deleted.reply_to || null,
          audio_duration_ms: deleted.audio_duration_ms || null,
          attachments: deleted.attachments || [],
          custom_timestamp: deleted.scheduled_for || deleted.created_at || null,
        }),
      }
    );
    await callbacks.refreshActiveEntry({ preserveScroll: true });
  });
}

function startInlineEdit(bubbleEl, entry, msg) {
  const bookSlug = state.book.meta.slug;
  const bodyEl = bubbleEl.querySelector('.bubble-body');
  if (!bodyEl || bubbleEl.dataset.editing === '1') return;
  bubbleEl.dataset.editing = '1';

  const wrap = document.createElement('div');
  wrap.className = 'inline-edit-wrap';
  wrap.innerHTML = `
    <textarea rows="3" dir="auto"></textarea>
    <div class="inline-edit-actions">
      <button type="button" class="tiny-btn accent-text promote-tm">✨ Open in Text-Maker</button>
      <div class="row-gap">
        <button type="button" class="ghost-btn compact-btn cancel-inline">Cancel</button>
        <button type="button" class="primary-btn compact-btn save-inline">Save</button>
      </div>
    </div>
  `;
  const ta = wrap.querySelector('textarea');
  ta.value = msg.body || '';
  bodyEl.replaceWith(wrap);
  ta.focus();
  ta.setSelectionRange(ta.value.length, ta.value.length);

  const commit = async () => {
    await api(
      `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`,
      { method: 'PUT', body: JSON.stringify({ body: ta.value }) }
    );
    await callbacks.refreshActiveEntry({ preserveScroll: true });
  };
  const cancel = () => renderMessageStream(getActiveEntry() || entry, { preserveScroll: true });

  wrap.querySelector('.save-inline').addEventListener('click', commit);
  wrap.querySelector('.cancel-inline').addEventListener('click', cancel);
  wrap.querySelector('.promote-tm').addEventListener('click', async () => {
    if (ta.value !== (msg.body || '')) {
      await api(
        `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`,
        { method: 'PUT', body: JSON.stringify({ body: ta.value }) }
      );
      await callbacks.reloadCurrentBook({ preserveScroll: true });
    }
    callbacks.openMessageInTextMaker(msg.id);
  });
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      cancel();
    } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      commit();
    }
  });
}

function setReplyTarget(msg) {
  state.replyToMsgId = msg ? msg.id : null;
  const bar = document.getElementById('replyStagingBar');
  if (!msg) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  document.getElementById('replyStagingLabel').textContent = `↩ Replying to: ${(msg.body || msg.media_name || 'Note').slice(0, 85)}`;
}

async function uploadAndStageFile(filename, blob, kindHint = 'file', durationMs = null) {
  const buf = await blob.arrayBuffer();
  const item = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/media`, {
    method: 'POST',
    body: JSON.stringify({ filename, bytes_base64: arrayBufferToBase64(buf) }),
  });
  const kind = kindHint === 'voice' ? 'voice' : item.kind === 'audio' ? 'voice' : item.kind;
  state.stagedAttachments.push({
    kind,
    media_url: item.relative_url,
    media_name: item.filename,
    size_bytes: item.size_bytes,
    duration_ms: durationMs,
  });
  renderAttachmentsTray();
}

function renderAttachmentsTray() {
  const tray = document.getElementById('attachmentsTray');
  if (!state.stagedAttachments.length) {
    tray.hidden = true;
    tray.innerHTML = '';
    return;
  }
  tray.hidden = false;
  tray.innerHTML = '';
  const bookSlug = state.book.meta.slug;
  state.stagedAttachments.forEach((att, idx) => {
    const chip = document.createElement('div');
    chip.className = 'staged-chip';
    const filename = att.media_url.replace(/^media\//, '');
    const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
    const thumb = att.kind === 'image' ? `<img src="${src}" alt="" />` : `<span>${att.kind === 'voice' ? '🎙️' : '📎'}</span>`;
    const durTxt = att.duration_ms ? ` (${formatDuration(att.duration_ms / 1000)})` : '';
    chip.innerHTML = `${thumb}<span>${escapeHtml(att.media_name)}${durTxt}</span><button type="button" class="tiny-btn">✕</button>`;
    chip.querySelector('button').addEventListener('click', () => {
      state.stagedAttachments.splice(idx, 1);
      renderAttachmentsTray();
    });
    tray.appendChild(chip);
  });
}

// ── SCHEDULE / BACKDATE PICKER ────────────────────────────────────────────────────
// `scheduleTarget == null` stages the timestamp for the next send; otherwise the
// picker reschedules an already-written note instead.
let scheduleTarget = null;

const SCHEDULE_FUTURE_PRESETS = [
  { label: 'Later Today (+3h)', at: () => new Date(Date.now() + 3 * 3600e3) },
  { label: 'Tomorrow 09:00', at: () => atLocalHour(1, 9) },
  { label: 'Tomorrow 20:00', at: () => atLocalHour(1, 20) },
  { label: 'Next Monday 09:00', at: nextMondayAt9 },
  { label: 'Next Month', at: nextMonthSameDay },
];

const SCHEDULE_PAST_PRESETS = [
  { label: '1 Hour Ago', at: () => new Date(Date.now() - 3600e3) },
  { label: 'Yesterday 20:00', at: () => atLocalHour(-1, 20) },
  { label: 'Last Week', at: () => new Date(Date.now() - 7 * 86400e3) },
];

function atLocalHour(dayOffset, hour) {
  const d = new Date();
  d.setDate(d.getDate() + dayOffset);
  d.setHours(hour, 0, 0, 0);
  return d;
}

function nextMondayAt9() {
  const d = new Date();
  d.setHours(9, 0, 0, 0);
  // 0 = Sunday … 6 = Saturday; `|| 7` keeps "next Monday" a full week away when today IS Monday.
  d.setDate(d.getDate() + (((8 - d.getDay()) % 7) || 7));
  return d;
}

function nextMonthSameDay() {
  const d = new Date();
  const day = d.getDate();
  d.setMonth(d.getMonth() + 1);
  if (d.getDate() !== day) d.setDate(0); // e.g. 31 Jan -> 28 Feb, never 3 Mar
  return d;
}

/** "Now" means the note just goes out, so it must not be staged at all. */
function isNowish(d) {
  return Math.abs(d.getTime() - Date.now()) < 60000;
}

function pad2(n) {
  return String(n).padStart(2, '0');
}

function fillScheduleInputs(d) {
  document.getElementById('schedDate').value =
    `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
  document.getElementById('schedTime').value = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function readScheduleDate() {
  const dv = document.getElementById('schedDate').value;
  const tv = document.getElementById('schedTime').value;
  if (!dv || !tv) return null;
  const [y, m, d] = dv.split('-').map(Number);
  const [hh, mm] = tv.split(':').map(Number);
  const out = new Date(y, m - 1, d, hh, mm, 0, 0);
  return Number.isNaN(out.getTime()) ? null : out;
}

function updateScheduleStatus(d) {
  const el = document.getElementById('scheduleStatus');
  if (!d) {
    el.textContent = '';
    el.className = 'schedule-status';
    return;
  }
  const delta = d.getTime() - Date.now();
  if (Math.abs(delta) < 60000) {
    el.textContent = '🕓 Now (sends immediately)';
    el.className = 'schedule-status is-now';
  } else if (delta > 0) {
    el.textContent = '⏳ Upcoming (Future Schedule)';
    el.className = 'schedule-status is-future';
  } else {
    el.textContent = '🕰️ Backdated (Past History)';
    el.className = 'schedule-status is-past';
  }
}

function renderPresetButtons(containerId, presets) {
  const box = document.getElementById(containerId);
  box.innerHTML = '';
  for (const p of presets) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'ghost-btn compact-btn';
    b.textContent = p.label;
    b.addEventListener('click', () => {
      const d = p.at();
      fillScheduleInputs(d);
      updateScheduleStatus(d);
    });
    box.appendChild(b);
  }
}

function initScheduleModal() {
  const modal = document.getElementById('scheduleModal');
  renderPresetButtons('futurePresets', SCHEDULE_FUTURE_PRESETS);
  renderPresetButtons('pastPresets', SCHEDULE_PAST_PRESETS);

  const sync = () => updateScheduleStatus(readScheduleDate());
  for (const id of ['schedDate', 'schedTime']) {
    document.getElementById(id).addEventListener('input', sync);
    document.getElementById(id).addEventListener('change', sync);
  }

  document.getElementById('schedCancelBtn').addEventListener('click', () => modal.close());
  document.getElementById('schedResetBtn').addEventListener('click', () => {
    fillScheduleInputs(new Date());
    sync();
  });

  document.getElementById('scheduleForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const picked = readScheduleDate();
    if (!picked) {
      showToast('Pick a valid local date and time first');
      return;
    }
    modal.close();

    // Existing note -> persist the new timestamp straight away.
    if (scheduleTarget) {
      const { entry, msg } = scheduleTarget;
      scheduleTarget = null;
      await setMessageTimestamp(entry, msg, { timestamp: picked.toISOString() });
      showToast(
        isNowish(picked)
          ? 'Note delivered now'
          : `${picked.getTime() > Date.now() ? '⏳ Rescheduled to' : '🕰️ Moved to'} ${formatLocalDateTime(picked.toISOString())}`
      );
      return;
    }

    // Fresh note -> stage it for the next send (or clear it when "now").
    state.stagedTimestamp = isNowish(picked) ? null : picked.toISOString();
    renderStagedTimeBanner();
    document.getElementById('composerInput')?.focus();
  });
}

/** Opens the picker for the composer, or for one existing note when given a target. */
export function openScheduleModal(target = null) {
  scheduleTarget = target;
  const modal = document.getElementById('scheduleModal');
  document.getElementById('scheduleModalHeading').textContent = target
    ? '🕒 Change Date / Reschedule'
    : '🕒 Schedule / Backdate This Note';

  const initial = target
    ? new Date(target.msg.scheduled_for || target.msg.created_at || Date.now())
    : state.stagedTimestamp
      ? new Date(state.stagedTimestamp)
      : new Date();
  fillScheduleInputs(initial);
  updateScheduleStatus(initial);
  if (!modal.open) modal.showModal();
}

/** Banner above the composer + dynamic Send button label. */
export function renderStagedTimeBanner() {
  const banner = document.getElementById('stagedTimeBanner');
  const sendBtn = document.getElementById('sendBtn');
  const ts = state.stagedTimestamp;

  if (!ts) {
    banner.hidden = true;
    banner.innerHTML = '';
    if (sendBtn) {
      sendBtn.innerHTML = `${iconSvg('send', 16, 'send-btn-ico')}<span class="send-btn-label">Send</span>`;
      sendBtn.classList.remove('is-schedule', 'is-backdate');
    }
    return;
  }

  const future = new Date(ts).getTime() > Date.now();
  banner.hidden = false;
  banner.innerHTML = `
    <span class="staged-time-label">${future ? '⏳ Scheduled for' : '🕰️ Backdating to'}
      <strong>${escapeHtml(formatLocalDateTime(ts))}</strong></span>
    <span class="staged-time-actions">
      <button type="button" class="tiny-btn staged-edit">Edit</button>
      <button type="button" class="tiny-btn staged-clear" title="Clear and send now">✕</button>
    </span>`;
  banner.querySelector('.staged-edit').addEventListener('click', () => openScheduleModal());
  banner.querySelector('.staged-clear').addEventListener('click', () => {
    state.stagedTimestamp = null;
    renderStagedTimeBanner();
    document.getElementById('composerInput')?.focus();
  });

  if (sendBtn) {
    sendBtn.innerHTML = `<span class="send-btn-label send-btn-timed">${future ? '⏳ Schedule' : '🕰️ Log Past'}</span>`;
    sendBtn.classList.toggle('is-schedule', future);
    sendBtn.classList.toggle('is-backdate', !future);
  }
}

/** Moves an existing note to another moment, or pushes a queued note live. */
async function setMessageTimestamp(entry, msg, body) {
  await api(
    `/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}/timestamp`,
    { method: 'POST', body: JSON.stringify(body) }
  );
  await callbacks.refreshActiveEntry({ preserveScroll: true });
}

export async function sendNowMessage(entry, msg) {
  await setMessageTimestamp(entry, msg, { send_now: true });
  showToast('⚡ Note delivered now');
}

async function submitComposer() {
  if (!state.book || !state.entrySlug) return;
  const input = document.getElementById('composerInput');
  const body = input.value.trim();
  const staged = [...state.stagedAttachments];
  if (!body && !staged.length) return;

  const primary = staged[0] || null;
  const extras = staged.slice(1).map((a) => ({
    kind: a.kind,
    media_url: a.media_url,
    media_name: a.media_name,
    size_bytes: a.size_bytes,
  }));
  const kind = primary ? primary.kind : hasRichMarkers(body) ? 'component' : 'text';
  const stagedTs = state.stagedTimestamp || null;

  await api(
    `/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}/messages`,
    {
      method: 'POST',
      body: JSON.stringify({
        kind,
        body,
        media_url: primary?.media_url || null,
        media_name: primary?.media_name || null,
        reply_to: state.replyToMsgId || null,
        audio_duration_ms: primary?.duration_ms || null,
        attachments: extras,
        custom_timestamp: stagedTs,
      }),
    }
  );

  input.value = '';
  input.style.height = 'auto';
  state.stagedAttachments = [];
  renderAttachmentsTray();
  state.stagedTimestamp = null;
  renderStagedTimeBanner();
  setReplyTarget(null);
  closeComposerPopover();
  closeEmojiPicker();

  if (stagedTs) {
    const future = new Date(stagedTs).getTime() > Date.now();
    showToast(
      future
        ? `⏳ Scheduled for ${formatLocalDateTime(stagedTs)}`
        : `🕰️ Logged to ${formatLocalDateTime(stagedTs)}`
    );
  }

  await callbacks.refreshActiveEntry();
  input.focus();
}

// LIVE WAVEFORM VOICE RECORDER (WITH PAUSE/RESUME + SIMULTANEOUS CAPTION TYPING)
async function startVoiceRecording() {
  if (!state.book || !state.entrySlug) return;
  if (state.mediaRecorder && state.mediaRecorder.state !== 'inactive') {
    stopVoiceRecording(false);
    return;
  }
  if (!navigator.mediaDevices?.getUserMedia) {
    document.getElementById('mobileVoiceCapture').click();
    return;
  }

  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const mime = MediaRecorder.isTypeSupported('audio/ogg;codecs=opus')
      ? 'audio/ogg;codecs=opus'
      : MediaRecorder.isTypeSupported('audio/webm;codecs=opus')
        ? 'audio/webm;codecs=opus'
        : '';
    const rec = mime ? new MediaRecorder(stream, { mimeType: mime }) : new MediaRecorder(stream);
    state.recStream = stream;
    state.recChunks = [];
    state.recSeconds = 0;
    state.recPaused = false;
    state.recDiscarded = false;

    rec.ondataavailable = (e) => {
      if (e.data.size > 0) state.recChunks.push(e.data);
    };
    rec.onstop = async () => {
      cleanupRecorderVisuals();
      if (state.recDiscarded) return;
      const ext = mime.includes('ogg') ? 'ogg' : 'webm';
      const blob = new Blob(state.recChunks, { type: mime || 'audio/webm' });
      const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
      await uploadAndStageFile(`voice-${ts}.${ext}`, blob, 'voice', state.recSeconds * 1000);
      showToast('Voice memo attached — press Enter to send with your caption');
      document.getElementById('composerInput')?.focus();
    };

    rec.start();
    state.mediaRecorder = rec;
    document.getElementById('recordingBar').hidden = false;
    document.getElementById('recTimerLabel').textContent = '0:00';
    document.getElementById('recPauseBtn').textContent = '⏸ Pause';

    state.recTimer = setInterval(() => {
      if (!state.recPaused) {
        state.recSeconds += 1;
        document.getElementById('recTimerLabel').textContent = formatDuration(state.recSeconds);
      }
    }, 1000);

    // Live audio waveform visualization
    try {
      const AudioCtx = window.AudioContext || window.webkitAudioContext;
      const ctx = new AudioCtx();
      const srcNode = ctx.createMediaStreamSource(stream);
      const analyser = ctx.createAnalyser();
      analyser.fftSize = 64;
      srcNode.connect(analyser);
      state.recAudioCtx = ctx;
      state.recAnalyser = analyser;
      drawLiveWaveform();
    } catch {}
  } catch (err) {
    showToast(`Microphone unavailable (${err.message}). Use 🎤 capture instead.`);
  }
}

function drawLiveWaveform() {
  const canvas = document.getElementById('recWaveCanvas');
  if (!canvas || !state.recAnalyser) return;
  const ctx = canvas.getContext('2d');
  const data = new Uint8Array(state.recAnalyser.frequencyBinCount);

  const loop = () => {
    if (!state.recAnalyser) return;
    state.recAnimFrame = requestAnimationFrame(loop);
    state.recAnalyser.getByteFrequencyData(data);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const barW = 4;
    const gap = 2;
    const count = Math.floor(canvas.width / (barW + gap));
    ctx.fillStyle = state.recPaused ? '#64748b' : '#f87171';
    for (let i = 0; i < count; i++) {
      const v = data[i % data.length] / 255;
      const h = Math.max(3, Math.round(v * canvas.height));
      ctx.fillRect(i * (barW + gap), (canvas.height - h) / 2, barW, h);
    }
  };
  loop();
}

function togglePauseRecording() {
  const rec = state.mediaRecorder;
  if (!rec) return;
  if (rec.state === 'recording') {
    rec.pause();
    state.recPaused = true;
    document.getElementById('recPauseBtn').textContent = '▶ Resume';
  } else if (rec.state === 'paused') {
    rec.resume();
    state.recPaused = false;
    document.getElementById('recPauseBtn').textContent = '⏸ Pause';
  }
}

function stopVoiceRecording(discard) {
  state.recDiscarded = discard;
  if (state.mediaRecorder && state.mediaRecorder.state !== 'inactive') {
    state.mediaRecorder.stop();
  } else {
    cleanupRecorderVisuals();
  }
}

function cleanupRecorderVisuals() {
  clearInterval(state.recTimer);
  if (state.recAnimFrame) cancelAnimationFrame(state.recAnimFrame);
  state.recAnimFrame = null;
  state.recAnalyser = null;
  if (state.recAudioCtx) {
    state.recAudioCtx.close().catch(() => {});
    state.recAudioCtx = null;
  }
  if (state.recStream) {
    state.recStream.getTracks().forEach((t) => t.stop());
    state.recStream = null;
  }
  state.mediaRecorder = null;
  document.getElementById('recordingBar').hidden = true;
}

// [[ WIKI-LINK AUTOCOMPLETE & / SLASH COMMANDS
function detectComposerPopover(ta) {
  const pos = ta.selectionStart;
  const before = ta.value.slice(0, pos);

  const wikiMatch = before.match(/\[\[([^\]\n]*)$/);
  if (wikiMatch) {
    const q = wikiMatch[1].toLowerCase();
    const topics = (state.book?.entries || []).filter(
      (e) => e.title.toLowerCase().includes(q) || e.slug.toLowerCase().includes(q)
    );
    if (topics.length) {
      popoverMode = 'wiki';
      activePopoverItems = topics.slice(0, 8).map((t) => ({
        icon: t.icon || '📓',
        label: t.title,
        sub: t.slug,
        apply: () => {
          const start = pos - wikiMatch[0].length;
          const insert = `[[${t.slug}|${t.title}]]`;
          ta.value = ta.value.slice(0, start) + insert + ta.value.slice(pos);
          ta.setSelectionRange(start + insert.length, start + insert.length);
          closeComposerPopover();
          ta.focus();
        },
      }));
      renderComposerPopover();
      return;
    }
  }

  const slashMatch = before.match(/(?:^|\n)(\/[a-z]*)$/);
  if (slashMatch) {
    const q = slashMatch[1].toLowerCase();
    const cmds = SLASH_COMMANDS.filter((c) => c.cmd.startsWith(q));
    if (cmds.length) {
      popoverMode = 'slash';
      activePopoverItems = cmds.map((c) => ({
        icon: c.icon,
        label: `${c.cmd} — ${c.label}`,
        sub: '',
        apply: () => {
          const start = pos - slashMatch[1].length;
          if (c.action === 'record-voice') {
            ta.value = ta.value.slice(0, start) + ta.value.slice(pos);
            closeComposerPopover();
            startVoiceRecording();
            return;
          }
          if (c.action === 'schedule') {
            ta.value = ta.value.slice(0, start) + ta.value.slice(pos);
            autoResizeTextarea(ta);
            closeComposerPopover();
            openScheduleModal();
            return;
          }
          const txt = typeof c.snippet === 'function' ? c.snippet() : c.snippet;
          ta.value = ta.value.slice(0, start) + txt + ta.value.slice(pos);
          ta.setSelectionRange(start + txt.length, start + txt.length);
          autoResizeTextarea(ta);
          closeComposerPopover();
          ta.focus();
        },
      }));
      renderComposerPopover();
      return;
    }
  }

  closeComposerPopover();
}

function renderComposerPopover() {
  const pop = document.getElementById('composerPopover');
  pop.innerHTML = '';
  activePopoverItems.forEach((it, idx) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `popover-item ${idx === 0 ? 'active' : ''}`;
    btn.innerHTML = `<span>${escapeHtml(it.icon)} ${escapeHtml(it.label)}</span><span class="sub">${escapeHtml(it.sub)}</span>`;
    btn.addEventListener('mousedown', (ev) => {
      ev.preventDefault();
      it.apply();
    });
    pop.appendChild(btn);
  });
  pop.hidden = false;
}

function handlePopoverKeydown(e) {
  const pop = document.getElementById('composerPopover');
  if (pop.hidden) return false;
  const els = Array.from(pop.querySelectorAll('.popover-item'));
  if (!els.length) return false;
  const idx = els.findIndex((el) => el.classList.contains('active'));
  if (e.key === 'Escape') {
    e.preventDefault();
    closeComposerPopover();
    return true;
  }
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    const next = (idx + 1) % els.length;
    els.forEach((el, j) => el.classList.toggle('active', j === next));
    return true;
  }
  if (e.key === 'ArrowUp') {
    e.preventDefault();
    const prev = (idx - 1 + els.length) % els.length;
    els.forEach((el, j) => el.classList.toggle('active', j === prev));
    return true;
  }
  if (e.key === 'Enter' || e.key === 'Tab') {
    e.preventDefault();
    activePopoverItems[idx >= 0 ? idx : 0]?.apply();
    return true;
  }
  return false;
}

export function closeComposerPopover() {
  popoverMode = null;
  activePopoverItems = [];
  const pop = document.getElementById('composerPopover');
  if (pop) pop.hidden = true;
}

// ── MESSENGER-STYLE EMOJI PICKER POPOVER ─────────────────────────────────────
const RECENT_EMOJI_KEY = 'oru-studio-recent-emojis';
const DEFAULT_RECENT_EMOJIS = ['😀', '😂', '❤️', '👍', '🔥', '✨', '🙏', '🎉', '💡', '📌', '✅', '🚀', '🎙️', '📖', '🤔', '👏'];

const EMOJI_CATEGORIES = [
  { id: 'recent', icon: '🕒', label: 'Recent', items: [] },
  {
    id: 'smileys',
    icon: '😀',
    label: 'Smileys',
    items: [
      ['😀', 'grin smile happy'], ['😃', 'smile happy joy'], ['😄', 'laugh grin'], ['😁', 'beam grin'],
      ['😅', 'sweat laugh relief'], ['😂', 'joy laugh tears'], ['🤣', 'rofl laugh'], ['😊', 'blush smile warm'],
      ['😇', 'angel innocent'], ['🙂', 'slight smile'], ['😉', 'wink'], ['😍', 'heart eyes love'],
      ['🥰', 'love hearts'], ['😘', 'kiss love'], ['😋', 'yum delicious'], ['😎', 'cool sunglasses'],
      ['🤩', 'star eyes wow'], ['🥳', 'party celebrate'], ['🤔', 'think idea hmm'], ['🤨', 'raised eyebrow'],
      ['😐', 'neutral'], ['🙄', 'eyeroll'], ['😮', 'wow surprised'], ['😴', 'sleep tired'],
      ['😌', 'relieved calm'], ['😢', 'cry sad'], ['😭', 'sob cry'], ['😤', 'triumph huff'],
      ['😠', 'angry mad'], ['🤯', 'mind blown'], ['😱', 'shock scared'], ['🤗', 'hug warm'],
      ['🤭', 'oops giggle'], ['🤫', 'shh quiet secret'], ['🫡', 'salute respect'], ['🫠', 'melt'],
      ['🤓', 'nerd geek study'], ['🧐', 'monocle inspect'], ['🥺', 'pleading'], ['🫶', 'heart hands'],
    ],
  },
  {
    id: 'gestures',
    icon: '👍',
    label: 'Gestures',
    items: [
      ['👍', 'thumbs up yes ok like'], ['👎', 'thumbs down no'], ['👌', 'ok hand perfect'], ['✌️', 'peace victory'],
      ['🤞', 'fingers crossed luck'], ['🤟', 'love you'], ['👏', 'clap applause'], ['🙌', 'hooray hands'],
      ['🙏', 'pray thanks please'], ['🤝', 'handshake deal'], ['💪', 'strong muscle'], ['✍️', 'write author pen'],
      ['👋', 'wave hello bye'], ['🤚', 'hand stop'], ['👉', 'point right'], ['👈', 'point left'],
      ['👆', 'point up'], ['👇', 'point down'], ['☝️', 'index one'], ['🫶', 'heart hands love'],
      ['👀', 'eyes look watch'], ['🧠', 'brain think smart'], ['🫀', 'heart'], ['🗣️', 'speak voice talk'],
    ],
  },
  {
    id: 'symbols',
    icon: '❤️',
    label: 'Hearts & Symbols',
    items: [
      ['❤️', 'red heart love'], ['🧡', 'orange heart'], ['💛', 'yellow heart'], ['💚', 'green heart'],
      ['💙', 'blue heart'], ['💜', 'purple heart'], ['🖤', 'black heart'], ['🤍', 'white heart'],
      ['💔', 'broken heart'], ['❤️‍🔥', 'fire heart'], ['✨', 'sparkles magic star'], ['⭐', 'star'],
      ['🌟', 'glowing star'], ['🔥', 'fire hot lit'], ['💯', '100 hundred perfect'], ['✅', 'check done ok'],
      ['❌', 'cross x no wrong'], ['⚠️', 'warning alert'], ['❗', 'exclamation important'], ['❓', 'question help'],
      ['💡', 'idea lightbulb tip'], ['🔔', 'bell notify'], ['🔕', 'mute bell'], ['🔒', 'lock private readonly'],
      ['🔓', 'unlock open'], ['🔑', 'key'], ['🏷️', 'tag label'], ['🔗', 'link chain'],
      ['➡️', 'arrow right'], ['⬅️', 'arrow left'], ['⬆️', 'arrow up'], ['⬇️', 'arrow down'],
      ['🔄', 'sync refresh update'], ['➕', 'plus add'], ['➖', 'minus'], ['💬', 'chat speech message'],
    ],
  },
  {
    id: 'work',
    icon: '📌',
    label: 'Work & Study',
    items: [
      ['📌', 'pin tack'], ['📍', 'location pin'], ['📝', 'memo note write'], ['📓', 'notebook diary'],
      ['📖', 'book read open'], ['📚', 'books library'], ['🗂️', 'folder archive files'], ['📁', 'folder'],
      ['📎', 'paperclip attach'], ['📅', 'calendar date journal'], ['🕒', 'clock time schedule'], ['⏳', 'hourglass upcoming wait'],
      ['🎙️', 'mic voice record podcast'], ['🎧', 'headphones audio'], ['🎬', 'video film'], ['🖼️', 'photo image picture'],
      ['💻', 'laptop computer code'], ['📱', 'phone mobile'], ['🖥️', 'desktop screen'], ['⌨️', 'keyboard'],
      ['📊', 'chart graph stats'], ['📈', 'chart up growth'], ['📉', 'chart down'], ['💰', 'money bag price'],
      ['🚀', 'rocket launch publish release'], ['☁️', 'cloud sync'], ['📡', 'satellite lan broadcast'], ['📥', 'inbox receive download'],
      ['📤', 'outbox upload send'], ['🔍', 'search find'], ['⚙️', 'gear settings'], ['🛠️', 'tools build fix'],
    ],
  },
  {
    id: 'nature',
    icon: '🌿',
    label: 'Nature & Food',
    items: [
      ['☀️', 'sun sunny'], ['🌤️', 'partly sunny'], ['🌧️', 'rain'], ['⛈️', 'storm'],
      ['🌈', 'rainbow'], ['🌙', 'moon night'], ['⚡', 'lightning zap instant'], ['❄️', 'snow cold'],
      ['🌿', 'leaf herb nature'], ['🌱', 'seedling grow'], ['🌳', 'tree'], ['🌸', 'blossom flower'],
      ['🌹', 'rose flower'], ['🌻', 'sunflower'], ['🌊', 'wave ocean'], ['🏔️', 'mountain'],
      ['☕', 'coffee cafe morning'], ['🍵', 'tea green'], ['🍕', 'pizza food'], ['🍔', 'burger'],
      ['🍎', 'apple fruit'], ['🍓', 'strawberry'], ['🍰', 'cake birthday'], ['🍫', 'chocolate'],
    ],
  },
  {
    id: 'activities',
    icon: '🎉',
    label: 'Activities',
    items: [
      ['🎉', 'party confetti celebrate'], ['🎊', 'confetti'], ['🎈', 'balloon'], ['🎁', 'gift present'],
      ['🏆', 'trophy win award'], ['🥇', 'first medal gold'], ['🎯', 'target goal bullseye'], ['🎨', 'art paint design'],
      ['🎵', 'music note'], ['🎸', 'guitar music'], ['📷', 'camera photo'], ['🎮', 'game controller'],
      ['⚽', 'soccer football'], ['🏀', 'basketball'], ['🏃', 'run exercise'], ['🧘', 'meditate yoga'],
      ['✈️', 'plane travel flight'], ['🚗', 'car drive'], ['🏠', 'home house'], ['🌍', 'earth world globe'],
      ['👑', 'crown king vip'], ['💎', 'gem diamond'], ['🧭', 'compass explore'], ['🚩', 'flag'],
    ],
  },
];

let emojiPickerCat = 'recent';

function loadRecentEmojis() {
  try {
    const raw = JSON.parse(localStorage.getItem(RECENT_EMOJI_KEY) || 'null');
    if (Array.isArray(raw) && raw.length) return raw;
  } catch {}
  return [...DEFAULT_RECENT_EMOJIS];
}

function recordRecentEmoji(emoji) {
  const list = loadRecentEmojis().filter((e) => e !== emoji);
  list.unshift(emoji);
  try {
    localStorage.setItem(RECENT_EMOJI_KEY, JSON.stringify(list.slice(0, 32)));
  } catch {}
}

function insertEmojiIntoComposer(emoji) {
  const input = document.getElementById('composerInput');
  if (!input) return;
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? start;
  const before = input.value.slice(0, start);
  const after = input.value.slice(end);
  input.value = `${before}${emoji}${after}`;
  const nextPos = start + emoji.length;
  input.selectionStart = nextPos;
  input.selectionEnd = nextPos;
  autoResizeTextarea(input);
  input.focus();
  recordRecentEmoji(emoji);
}

export function closeEmojiPicker() {
  const pop = document.getElementById('emojiPopover');
  if (pop) pop.hidden = true;
}

function renderEmojiPickerBody(pop, query = '') {
  const grid = pop.querySelector('.emoji-grid');
  if (!grid) return;
  const q = query.trim().toLowerCase();
  let emojis = [];
  if (q) {
    const seen = new Set();
    for (const cat of EMOJI_CATEGORIES) {
      if (cat.id === 'recent') continue;
      for (const [ch, kw] of cat.items) {
        if (!seen.has(ch) && (kw.includes(q) || ch.includes(q))) {
          seen.add(ch);
          emojis.push(ch);
        }
      }
    }
  } else if (emojiPickerCat === 'recent') {
    emojis = loadRecentEmojis();
  } else {
    const cat = EMOJI_CATEGORIES.find((c) => c.id === emojiPickerCat);
    emojis = (cat?.items || []).map(([ch]) => ch);
  }

  grid.innerHTML = '';
  if (!emojis.length) {
    grid.innerHTML = '<div class="emoji-empty">No matching emojis</div>';
    return;
  }
  const frag = document.createDocumentFragment();
  for (const ch of emojis) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'emoji-cell';
    btn.textContent = ch;
    btn.title = ch;
    btn.addEventListener('mousedown', (ev) => {
      // Keep selection/caret intact inside the composer textarea!
      ev.preventDefault();
    });
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      insertEmojiIntoComposer(ch);
      if (emojiPickerCat === 'recent' && !q) {
        renderEmojiPickerBody(pop, '');
      }
    });
    frag.appendChild(btn);
  }
  grid.appendChild(frag);
}

function initEmojiPicker() {
  const btn = document.getElementById('emojiPickerBtn');
  const pop = document.getElementById('emojiPopover');
  if (!btn || !pop) return;

  pop.innerHTML = `
    <div class="emoji-search-bar">
      <input type="search" id="emojiSearchInput" placeholder="Search emojis (smile, fire, book, heart...)" autocomplete="off" />
    </div>
    <div class="emoji-cat-tabs" role="tablist">
      ${EMOJI_CATEGORIES.map(
        (c) => `<button type="button" class="emoji-cat-btn ${c.id === emojiPickerCat ? 'active' : ''}" data-ecat="${c.id}" title="${escapeHtml(c.label)}">${c.icon}</button>`
      ).join('')}
    </div>
    <div class="emoji-grid"></div>
  `;

  const searchInput = pop.querySelector('#emojiSearchInput');
  pop.addEventListener('click', (ev) => ev.stopPropagation());

  pop.querySelectorAll('.emoji-cat-btn').forEach((tab) => {
    tab.addEventListener('click', () => {
      emojiPickerCat = tab.dataset.ecat;
      if (searchInput) searchInput.value = '';
      pop.querySelectorAll('.emoji-cat-btn').forEach((t) => t.classList.toggle('active', t === tab));
      renderEmojiPickerBody(pop, '');
    });
  });

  searchInput?.addEventListener('input', () => {
    renderEmojiPickerBody(pop, searchInput.value);
  });

  searchInput?.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      closeEmojiPicker();
      document.getElementById('composerInput')?.focus();
    }
  });

  btn.addEventListener('click', (ev) => {
    ev.stopPropagation();
    const opening = pop.hidden;
    closeComposerPopover();
    pop.hidden = !opening;
    if (opening) {
      if (searchInput) searchInput.value = '';
      renderEmojiPickerBody(pop, '');
      searchInput?.focus();
    }
  });

  document.addEventListener('click', () => {
    if (!pop.hidden) pop.hidden = true;
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !pop.hidden) {
      pop.hidden = true;
      document.getElementById('composerInput')?.focus();
    }
  });
}
