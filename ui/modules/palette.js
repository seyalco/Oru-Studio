// Global Command Palette (Ctrl+K), Book Vault Switcher, New/Edit Topic Modal, Move Message Modal, Context Menu.

import { api, escapeHtml, showConfirmDialog, showToast } from './api.js';
import { iconSvg } from './icons.js';
import { getActiveEntry, state, TOPIC_COLORS } from './state.js';

let callbacks = {};
let selectedTopicColor = TOPIC_COLORS[0];
let activeShareTarget = null; // { kind: 'authored', slug, title } | { kind: 'received', id, title }
let activeShareTransport = 'auto'; // 'auto' | 'lan' | 'remote'
let qrCamStream = null;
let qrScanTimer = null;
let activeVaultTab = 'books'; // 'books' | 'library'
let vaultFilterText = '';

/**
 * A topic only exists inside a book, so every topic entry point must have one.
 * Returns false (after steering the user to the dialog that unblocks them)
 * instead of returning silently, which is what made the empty state look dead.
 */
function requireBook() {
  if (state.book) return true;
  showToast('Create a book first — topics are saved inside a book.');
  const dlg = document.getElementById('newBookDialog');
  if (dlg && !dlg.open) {
    document.getElementById('vaultModal')?.close();
    document.getElementById('topicModal')?.close();
    dlg.showModal();
    document.getElementById('nbTitle')?.focus();
  }
  return false;
}

export function initPaletteAndModals(cbs) {
  callbacks = cbs;

  // Vault switcher modal
  const closeVaultMenus = () => {
    const fm = document.getElementById('vaultFooterMoreMenu');
    if (fm) fm.hidden = true;
    document.getElementById('vaultFooterMoreBtn')?.setAttribute('aria-expanded', 'false');
    document.querySelectorAll('#vaultModal .vault-row-menu').forEach((m) => {
      m.hidden = true;
    });
  };
  document.getElementById('vaultSwitcherBtn').addEventListener('click', openVaultModal);
  document.getElementById('sidebarBookTitle').addEventListener('click', openVaultModal);
  document.getElementById('closeVaultModal').addEventListener('click', () => {
    closeVaultMenus();
    document.getElementById('vaultModal').close();
  });
  document.getElementById('vaultModal')?.addEventListener('click', (ev) => {
    if (!ev.target.closest('.vault-more-wrap') && !ev.target.closest('.vault-row-more-wrap')) {
      closeVaultMenus();
    }
  });
  document.getElementById('vaultFooterMoreBtn')?.addEventListener('click', (ev) => {
    ev.stopPropagation();
    const menu = document.getElementById('vaultFooterMoreMenu');
    if (!menu) return;
    const willOpen = menu.hidden;
    closeVaultMenus();
    menu.hidden = !willOpen;
    ev.currentTarget.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  });
  document.querySelectorAll('#vaultTabsSwitch [data-vtab]').forEach((tabBtn) => {
    tabBtn.addEventListener('click', () => {
      activeVaultTab = tabBtn.dataset.vtab === 'library' ? 'library' : 'books';
      renderVaultModalContents();
    });
  });
  document.getElementById('vaultSearchInput')?.addEventListener('input', (ev) => {
    vaultFilterText = ev.target.value || '';
    renderVaultModalContents();
  });
  document.getElementById('openNewBookFromVault').addEventListener('click', () => {
    closeVaultMenus();
    document.getElementById('vaultModal').close();
    document.getElementById('newBookDialog').showModal();
  });
  document.getElementById('openSubsFromVault')?.addEventListener('click', () => {
    closeVaultMenus();
    document.getElementById('vaultModal').close();
    callbacks.switchMode('received');
  });
  document.getElementById('openUploadFromVault')?.addEventListener('click', () => {
    closeVaultMenus();
    document.getElementById('vaultModal').close();
    callbacks.openUploadStaticSitePanel?.();
  });
  const importSrcBtn = document.getElementById('importSourceZipFromVaultBtn');
  const importSrcInput = document.getElementById('importSourceZipInput');
  importSrcBtn?.addEventListener('click', () => {
    closeVaultMenus();
    if (importSrcInput) {
      importSrcInput.value = '';
      importSrcInput.click();
    }
  });
  importSrcInput?.addEventListener('change', async () => {
    const file = importSrcInput.files?.[0];
    if (!file) return;
    const prevText = importSrcBtn ? importSrcBtn.textContent : '';
    if (importSrcBtn) {
      importSrcBtn.disabled = true;
      importSrcBtn.textContent = '⏳ Importing…';
    }
    try {
      const slugHint = file.name.replace(/\.oru-source\.zip$/i, '').replace(/\.zip$/i, '');
      const resp = await fetch(
        `/api/books/import-source-zip?slug=${encodeURIComponent(slugHint)}`,
        { method: 'POST', headers: { 'Content-Type': 'application/zip' }, body: file }
      );
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.error || `HTTP ${resp.status}`);
      document.getElementById('vaultModal')?.close();
      await callbacks.reloadBooks?.();
      if (data.slug) {
        state.entrySlug = null;
        await callbacks.loadBook(data.slug);
        callbacks.switchMode('notebook');
      }
      showToast(`✅ Imported editable source "${data.title || data.slug}"`);
    } catch (err) {
      showToast(`Import failed: ${err.message}`);
    } finally {
      if (importSrcBtn) {
        importSrcBtn.disabled = false;
        importSrcBtn.textContent = prevText || '📥 Import Editable Source (.zip)';
      }
    }
  });
  document.getElementById('openScanQrFromVault')?.addEventListener('click', () => {
    closeVaultMenus();
    document.getElementById('vaultModal').close();
    openScanQrModal();
  });
  document.getElementById('openScanQrFromSubsBtn')?.addEventListener('click', () => {
    openScanQrModal();
  });

  initShareAndScanQrModals();

  // New book dialog
  document.getElementById('cancelNewBook').addEventListener('click', () => document.getElementById('newBookDialog').close());
  document.getElementById('newBookForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const created = await api('/api/books', {
      method: 'POST',
      body: JSON.stringify({
        title: document.getElementById('nbTitle').value.trim(),
        slug: document.getElementById('nbSlug').value.trim() || null,
        author: document.getElementById('nbAuthor').value.trim() || null,
        default_locale: document.getElementById('nbLocale').value,
      }),
    });
    document.getElementById('newBookDialog').close();
    document.getElementById('newBookForm').reset();
    state.book = created;
    state.entrySlug = null;
    await callbacks.reloadBooks(created.meta.slug);
    showToast(`Created book "${created.meta.title}"`);
  });

  // Topic modal (Create & Edit)
  document.getElementById('newTopicBtn').addEventListener('click', () => openTopicModal(null));
  document.getElementById('emptyCreateTopicBtn').addEventListener('click', () => openTopicModal(null));
  document.getElementById('addChildTopicBtn')?.addEventListener('click', () => {
    const active = getActiveEntry();
    if (!active) return;
    openTopicModal(null, {
      defaultParentSlug: active.slug,
      defaultFolder: active.folder || '',
      defaultLocale: active.locale || state.book?.meta?.default_locale || 'en',
    });
  });
  document.getElementById('editTopicBtn').addEventListener('click', () => openTopicModal(getActiveEntry()));
  document.getElementById('chatHeaderId').addEventListener('click', (ev) => {
    if (ev.target.closest('.chat-breadcrumb')) return;
    openTopicModal(getActiveEntry());
  });
  document.getElementById('cancelTopicModal').addEventListener('click', () => document.getElementById('topicModal').close());

  document.getElementById('tmDeleteTopicBtn').addEventListener('click', async () => {
    const slug = document.getElementById('tmEditSlug').value;
    if (!slug || !state.book) return;
    const ok = await showConfirmDialog(
      'Delete Topic?',
      'This removes the topic and all its notes from this book. You can recreate it later, but messages will be deleted.',
      'Delete Topic',
      true
    );
    if (!ok) return;
    await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(slug)}`, {
      method: 'DELETE',
    });
    document.getElementById('topicModal').close();
    if (state.entrySlug === slug) state.entrySlug = null;
    await callbacks.reloadCurrentBook();
    showToast('Topic deleted');
  });

  document.getElementById('topicModalForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!requireBook()) return;
    const editSlug = document.getElementById('tmEditSlug').value.trim();
    const title = document.getElementById('tmTitle').value.trim();
    const icon = document.getElementById('tmIcon').value.trim() || '📓';
    const folder = document.getElementById('tmFolder').value || null;
    const parent_slug = document.getElementById('tmParent').value || null;
    const locale = document.getElementById('tmLocale').value || 'en';
    const tags = document
      .getElementById('tmTags')
      .value.split(',')
      .map((t) => t.trim().replace(/^#/, ''))
      .filter(Boolean);

    if (editSlug) {
      await api(
        `/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(editSlug)}/meta`,
        {
          method: 'PUT',
          body: JSON.stringify({
            title,
            icon,
            locale,
            folder,
            parent_slug,
            color: selectedTopicColor,
            tags,
          }),
        }
      );
      document.getElementById('topicModal').close();
      await callbacks.reloadCurrentBook({ preserveScroll: true });
      showToast(`Updated "${title}"`);
    } else {
      const slug = `topic-${Date.now().toString(36)}`;
      const created = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries`, {
        method: 'POST',
        body: JSON.stringify({
          slug,
          title,
          locale,
          pinned: false,
          icon,
          folder,
          parent_slug,
          color: selectedTopicColor,
          archived: false,
          tags,
          messages: [],
          created_at: '',
          updated_at: '',
        }),
      });
      document.getElementById('topicModal').close();
      if (parent_slug) {
        state.sidebarScopeSlug = parent_slug;
      }
      state.entrySlug = created.slug;
      await callbacks.reloadCurrentBook();
      showToast(parent_slug ? `Created child topic "${title}"` : `Created topic "${title}"`);
      document.getElementById('composerInput')?.focus();
    }
  });

  // Move message modal
  document.getElementById('cancelMoveModal').addEventListener('click', () => document.getElementById('moveMsgModal').close());
  document.getElementById('moveMsgForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!state.book || !state.entrySlug || !state.moveMsgId) return;
    const target = document.getElementById('moveTargetSelect').value;
    if (!target) return;
    await api(
      `/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}/messages/${encodeURIComponent(state.moveMsgId)}/move`,
      { method: 'POST', body: JSON.stringify({ target_entry: target }) }
    );
    state.moveMsgId = null;
    document.getElementById('moveMsgModal').close();
    await callbacks.reloadCurrentBook({ preserveScroll: true });
    showToast('Moved note to target topic');
  });

  // Command Palette (Ctrl+K)
  document.getElementById('openPaletteBtn').addEventListener('click', openCommandPalette);
  const pInput = document.getElementById('paletteInput');
  pInput.addEventListener('input', renderPaletteResults);
  pInput.addEventListener('keydown', (e) => {
    const items = Array.from(document.querySelectorAll('#paletteResults .palette-item'));
    if (!items.length) return;
    const idx = items.findIndex((el) => el.classList.contains('active'));
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      const next = (idx + 1) % items.length;
      items.forEach((el, j) => el.classList.toggle('active', j === next));
      items[next].scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      const prev = (idx - 1 + items.length) % items.length;
      items.forEach((el, j) => el.classList.toggle('active', j === prev));
      items[prev].scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter') {
      e.preventDefault();
      (items[idx >= 0 ? idx : 0] || items[0]).click();
    }
  });

  // Close floating context menu on any outside click
  document.addEventListener('click', () => {
    const cm = document.getElementById('contextMenu');
    if (cm && !cm.hidden) cm.hidden = true;
  });
}

function renderVaultModalContents() {
  const books = state.books || [];
  const subs = state.subscriptions || [];
  const hasSubs = subs.length > 0;
  const totalCount = books.length + subs.length;
  const isViewingReceived = state.viewerTarget?.kind === 'received';

  const tabsSwitch = document.getElementById('vaultTabsSwitch');
  const tabBooks = document.getElementById('vaultTabBooks');
  const tabLibrary = document.getElementById('vaultTabLibrary');
  if (tabsSwitch) {
    tabsSwitch.hidden = !hasSubs;
    if (!hasSubs) activeVaultTab = 'books';
    if (tabBooks) {
      tabBooks.textContent = `✍️ My Books (${books.length})`;
      tabBooks.classList.toggle('active', activeVaultTab === 'books');
      tabBooks.setAttribute('aria-selected', activeVaultTab === 'books' ? 'true' : 'false');
    }
    if (tabLibrary) {
      const updateCount = subs.filter((s) => s.has_update).length;
      tabLibrary.textContent = `☁️ Library (${subs.length})${updateCount ? ' ✨' : ''}`;
      tabLibrary.classList.toggle('active', activeVaultTab === 'library');
      tabLibrary.setAttribute('aria-selected', activeVaultTab === 'library' ? 'true' : 'false');
    }
  }

  const searchWrap = document.getElementById('vaultSearchWrap');
  if (searchWrap) searchWrap.hidden = totalCount <= 6;

  const q = vaultFilterText.trim().toLowerCase();
  const matchesFilter = (title, extra = '') =>
    !q || `${title || ''} ${extra || ''}`.toLowerCase().includes(q);

  const booksPanel = document.getElementById('vaultBooksPanel');
  const recSec = document.getElementById('vaultReceivedSection');
  if (booksPanel) booksPanel.hidden = hasSubs && activeVaultTab !== 'books';
  if (recSec) recSec.hidden = !hasSubs || activeVaultTab !== 'library';

  const closeRowMenus = () => {
    document.querySelectorAll('#vaultModal .vault-row-menu').forEach((m) => {
      m.hidden = true;
    });
  };
  const positionRowMenu = (anchorBtn, menu) => {
    const r = anchorBtn.getBoundingClientRect();
    const mw = 220;
    const left = Math.max(12, Math.min(window.innerWidth - mw - 12, r.right - mw));
    const openUp = r.bottom + 76 > window.innerHeight;
    menu.style.left = `${left}px`;
    menu.style.top = openUp ? `${Math.max(12, r.top - 52)}px` : `${r.bottom + 6}px`;
  };

  // 1. Authored books list (calm, breathable rows)
  const list = document.getElementById('vaultList');
  list.innerHTML = '';
  const filteredBooks = books.filter((b) => matchesFilter(b.title, b.slug));
  if (!filteredBooks.length) {
    list.innerHTML = `<div class="vault-empty sub">${q ? 'No books match your filter.' : 'No authored books yet — tap + New Book below.'}</div>`;
  }
  for (const b of filteredBooks) {
    const active = !isViewingReceived && state.book?.meta?.slug === b.slug;
    const row = document.createElement('div');
    row.className = `vault-row${active ? ' is-active' : ''}`;

    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'vault-item-main';
    const avatarHtml = buildIdentityAvatarHtml({ title: b.title || b.slug, size: 'sm' });
    btn.innerHTML = `
      ${avatarHtml}
      <div class="vault-item-text">
        <div class="vault-item-title-line">
          <strong dir="auto">${escapeHtml(b.title)}</strong>
          ${active ? '<span class="vault-active-dot" title="Active book"></span>' : ''}
        </div>
        <span class="sub">v${escapeHtml(b.edition)} · Editable</span>
      </div>
    `;
    btn.addEventListener('click', async () => {
      document.getElementById('vaultModal').close();
      state.entrySlug = null;
      await callbacks.loadBook(b.slug);
      callbacks.switchMode('notebook');
    });

    const qrBtn = document.createElement('button');
    qrBtn.type = 'button';
    qrBtn.className = 'vault-icon-btn';
    qrBtn.title = `Share "${b.title}" via QR Code`;
    qrBtn.setAttribute('aria-label', `Share ${b.title} via QR Code`);
    qrBtn.innerHTML = iconSvg('qrCode', 17);
    qrBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      document.getElementById('vaultModal').close();
      openShareQrModal({ kind: 'authored', slug: b.slug, title: b.title });
    });

    const moreWrap = document.createElement('div');
    moreWrap.className = 'vault-row-more-wrap';
    const moreBtn = document.createElement('button');
    moreBtn.type = 'button';
    moreBtn.className = 'vault-icon-btn';
    moreBtn.title = `More actions for "${b.title}"`;
    moreBtn.setAttribute('aria-label', `More actions for ${b.title}`);
    moreBtn.innerHTML = iconSvg('moreVertical', 16);

    const rowMenu = document.createElement('div');
    rowMenu.className = 'vault-row-menu';
    rowMenu.setAttribute('role', 'menu');
    rowMenu.hidden = true;
    rowMenu.innerHTML = `
      <a class="viewer-menu-item" role="menuitem" href="/api/books/${encodeURIComponent(b.slug)}/export-source" download="${escapeHtml(b.slug)}.oru-source.zip">
        ${iconSvg('download', 15)} <span>Export Editable Source (.zip)</span>
      </a>
    `;
    moreBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      const willOpen = rowMenu.hidden;
      closeRowMenus();
      if (willOpen) {
        positionRowMenu(moreBtn, rowMenu);
        rowMenu.hidden = false;
      }
    });
    moreWrap.appendChild(moreBtn);
    moreWrap.appendChild(rowMenu);

    row.appendChild(btn);
    row.appendChild(qrBtn);
    row.appendChild(moreWrap);
    list.appendChild(row);
  }

  // 2. Subscriptions & Hosted Static Sites list
  const recList = document.getElementById('vaultReceivedList');
  if (recList) {
    recList.innerHTML = '';
    const filteredSubs = subs.filter((s) => matchesFilter(s.title, s.source));
    if (!filteredSubs.length && hasSubs) {
      recList.innerHTML = '<div class="vault-empty sub">No subscriptions or sites match your filter.</div>';
    }
    for (const s of filteredSubs) {
      const isActiveSub = isViewingReceived && state.viewerTarget?.id === s.id;
      const row = document.createElement('div');
      row.className = `vault-row${isActiveSub ? ' is-active' : ''}${s.has_update ? ' has-update' : ''}`;

      const isUploaded = s.source_kind === 'upload' || s.source_kind === 'site_folder';
      const statusDotClass = s.last_error
        ? 'status-error'
        : s.has_update
          ? 'status-update'
          : s.installed_edition
            ? 'status-synced'
            : 'status-pending';
      const statusLabel = s.last_error
        ? 'Needs attention'
        : s.has_update
          ? 'Update available'
          : s.installed_edition
            ? (isUploaded ? `Hosted · v${s.installed_edition}` : `Synced · v${s.installed_edition}`)
            : 'Ready to sync';

      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'vault-item-main';
      const avatarHtml = buildIdentityAvatarHtml({
        title: s.title,
        faviconUrl: s.favicon_url,
        siteKind: s.site_kind,
        size: 'sm',
        hasUpdate: Boolean(s.has_update),
      });
      btn.innerHTML = `
        ${avatarHtml}
        <div class="vault-item-text">
          <div class="vault-item-title-line">
            <strong dir="auto">${escapeHtml(s.title)}</strong>
            ${isActiveSub ? '<span class="vault-active-dot" title="Currently reading"></span>' : ''}
          </div>
          <span class="sub vault-item-status"><i class="vault-status-dot ${statusDotClass}"></i>${escapeHtml(statusLabel)}</span>
        </div>
      `;
      btn.addEventListener('click', () => {
        document.getElementById('vaultModal').close();
        if (s.installed_edition) {
          callbacks.openReceivedBookInViewer(s.id);
        } else {
          callbacks.switchMode('received');
        }
      });

      const qrBtn = document.createElement('button');
      qrBtn.type = 'button';
      qrBtn.className = 'vault-icon-btn';
      qrBtn.title = `Share "${s.title}" via QR Code`;
      qrBtn.setAttribute('aria-label', `Share ${s.title} via QR Code`);
      qrBtn.innerHTML = iconSvg('qrCode', 17);
      qrBtn.addEventListener('click', (ev) => {
        ev.stopPropagation();
        document.getElementById('vaultModal').close();
        openShareQrModal({ kind: 'received', id: s.id, title: s.title });
      });

      const moreWrap = document.createElement('div');
      moreWrap.className = 'vault-row-more-wrap';
      const moreBtn = document.createElement('button');
      moreBtn.type = 'button';
      moreBtn.className = 'vault-icon-btn';
      moreBtn.title = `More actions for "${s.title}"`;
      moreBtn.setAttribute('aria-label', `More actions for ${s.title}`);
      moreBtn.innerHTML = iconSvg('moreVertical', 16);

      const rowMenu = document.createElement('div');
      rowMenu.className = 'vault-row-menu';
      rowMenu.setAttribute('role', 'menu');
      rowMenu.hidden = true;
      const openLibItem = document.createElement('button');
      openLibItem.type = 'button';
      openLibItem.className = 'viewer-menu-item';
      openLibItem.setAttribute('role', 'menuitem');
      openLibItem.textContent = '📚 Manage in Library';
      openLibItem.addEventListener('click', () => {
        document.getElementById('vaultModal').close();
        callbacks.switchMode('received');
      });
      rowMenu.appendChild(openLibItem);

      moreBtn.addEventListener('click', (ev) => {
        ev.stopPropagation();
        const willOpen = rowMenu.hidden;
        closeRowMenus();
        if (willOpen) {
          positionRowMenu(moreBtn, rowMenu);
          rowMenu.hidden = false;
        }
      });
      moreWrap.appendChild(moreBtn);
      moreWrap.appendChild(rowMenu);

      row.appendChild(btn);
      row.appendChild(qrBtn);
      row.appendChild(moreWrap);
      recList.appendChild(row);
    }
  }
}

export function openVaultModal() {
  const isViewingReceived = state.viewerTarget?.kind === 'received';
  const hasSubs = (state.subscriptions || []).length > 0;
  activeVaultTab = isViewingReceived && hasSubs ? 'library' : 'books';
  vaultFilterText = '';
  const searchInput = document.getElementById('vaultSearchInput');
  if (searchInput) searchInput.value = '';
  const fm = document.getElementById('vaultFooterMoreMenu');
  if (fm) fm.hidden = true;
  document.getElementById('vaultFooterMoreBtn')?.setAttribute('aria-expanded', 'false');
  renderVaultModalContents();
  document.getElementById('vaultModal').showModal();
}

// ── SHARE BOOK VIA QR & SCAN QR / PASTE LINK MODALS ─────────────────────────

async function openRemoteLinkSettingsFromShare() {
  const target = activeShareTarget;
  document.getElementById('shareQrModal')?.close();
  document.getElementById('vaultModal')?.close();
  if (target?.kind === 'authored' && target.slug && state.book?.meta?.slug !== target.slug) {
    await callbacks.loadBook?.(target.slug);
  }
  callbacks.switchMode?.('publish');
  setTimeout(() => {
    const form = document.getElementById('publishConfigForm');
    const input = document.getElementById('pubBaseUrl');
    form?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    input?.focus();
    input?.select?.();
  }, 80);
}

function syncShareTransportTabs(resolvedTransport, includeSource, isAuthored) {
  const sw = document.getElementById('shareQrTransportSwitch');
  const lanBtn = document.getElementById('shareQrTabLan');
  const remBtn = document.getElementById('shareQrTabRemote');
  if (!sw || !lanBtn || !remBtn) return;

  sw.hidden = !isAuthored;
  const isRemote = !includeSource && (resolvedTransport === 'network' || resolvedTransport === 'remote');
  lanBtn.classList.toggle('active', !isRemote);
  lanBtn.setAttribute('aria-selected', String(!isRemote));
  remBtn.classList.toggle('active', isRemote);
  remBtn.setAttribute('aria-selected', String(isRemote));
  remBtn.disabled = includeSource;
  remBtn.title = includeSource
    ? 'Editable Oru source sharing is Local Wi-Fi only (or export .oru-source.zip to share anywhere)'
    : 'Share over the internet via your configured Public Subscription URL';
}

async function loadShareQrPayload() {
  if (!activeShareTarget) return;
  const stage = document.getElementById('shareQrStage');
  const notice = document.getElementById('shareQrNotice');
  const linkBox = document.getElementById('shareQrLinkBox');
  const linkCode = document.getElementById('shareQrLinkCode');
  const linkLabel = document.getElementById('shareQrLinkLabel');
  const sub = document.getElementById('shareQrSub');
  const srcWrap = document.getElementById('shareQrSourceWrap');
  const srcChk = document.getElementById('shareQrIncludeSource');
  const remoteHint = document.getElementById('shareQrRemoteHint');

  const isAuthored = activeShareTarget.kind === 'authored';
  const includeSource = isAuthored && Boolean(srcChk.checked);
  if (includeSource) activeShareTransport = 'lan';

  syncShareTransportTabs(activeShareTransport === 'remote' ? 'remote' : 'lan', includeSource, isAuthored);

  stage.innerHTML = '<div class="sub">Preparing QR code…</div>';
  notice.hidden = true;
  linkBox.hidden = true;
  if (remoteHint) remoteHint.hidden = true;

  try {
    let data;
    if (isAuthored) {
      data = await api(`/api/share/book/${encodeURIComponent(activeShareTarget.slug)}/qr`, {
        method: 'POST',
        body: JSON.stringify({
          include_source: includeSource,
          transport: activeShareTransport,
        }),
      });
    } else {
      data = await api(`/api/share/subscription/${encodeURIComponent(activeShareTarget.id)}/qr`, {
        method: 'POST',
      });
    }

    const resolved = data.transport === 'network' || data.transport === 'remote' ? 'remote' : 'lan';
    activeShareTransport = resolved;
    syncShareTransportTabs(resolved, includeSource, isAuthored);

    const modeBadge = data.mode === 'source'
      ? '✍️ Editable Oru source (Local Wi-Fi)'
      : resolved === 'remote'
        ? '🌐 Internet Link'
        : '📡 Local Wi-Fi';
    sub.textContent = `${activeShareTarget.title} · ${modeBadge}${data.edition ? ` · v${data.edition}` : ''}`;

    srcWrap.hidden = !data.can_include_source;
    if (!data.can_include_source) srcChk.checked = false;

    if (data.needs_remote_setup) {
      notice.hidden = true;
      stage.innerHTML = `
        <div class="share-remote-setup">
          <div style="font-size:1.8rem;">🌐</div>
          <strong>Internet Link Not Configured Yet</strong>
          <p>To let others subscribe from anywhere over the internet, set a <strong>Public Subscription Base URL</strong> in <em>Publish &amp; Sync Settings</em> (Cloudflare R2, GitHub Pages, Dropbox, VPS, etc.).</p>
          <div class="share-remote-setup-actions">
            <button type="button" class="primary-btn compact-btn" id="shareQrSetupRemoteBtn">⚙ Configure Internet Link</button>
            <button type="button" class="ghost-btn compact-btn" id="shareQrUseLanNowBtn">📡 Use Instant Local Wi-Fi</button>
          </div>
        </div>
      `;
      document.getElementById('shareQrSetupRemoteBtn')?.addEventListener('click', () => {
        void openRemoteLinkSettingsFromShare();
      });
      document.getElementById('shareQrUseLanNowBtn')?.addEventListener('click', () => {
        activeShareTransport = 'lan';
        void loadShareQrPayload();
      });
      return;
    }

    if (data.notice) {
      notice.hidden = false;
      notice.className = `share-qr-notice ${data.mode === 'source' || data.lan_unavailable ? 'is-warn' : ''}`;
      const noticeText = data.same_network_required && data.mode !== 'source' && !data.lan_unavailable
        ? 'Keep both devices on the same network to receive updates.'
        : data.notice;
      notice.textContent = `${data.same_network_required ? '📡 ' : '🌐 '}${noticeText}`;
    }

    if (data.ok && data.qr_svg) {
      stage.innerHTML = data.qr_svg;
      linkBox.hidden = false;
      linkLabel.textContent = data.mode === 'source'
        ? 'Editable Oru Source Link (Local Wi-Fi)'
        : resolved === 'remote'
          ? 'Internet Subscription Link'
          : 'Local Wi-Fi Subscription Link';
      linkCode.textContent = data.share_url || data.raw_url || '';
      if (remoteHint) {
        remoteHint.hidden = !(isAuthored && !includeSource && resolved === 'lan' && !data.has_remote_link);
      }
    } else {
      stage.innerHTML = `<div class="muted" style="text-align:center;padding:0.8rem;">${escapeHtml(data.notice || 'QR code unavailable right now.')}</div>`;
      if (remoteHint && isAuthored && !data.has_remote_link) {
        remoteHint.hidden = false;
      }
    }
  } catch (err) {
    stage.innerHTML = `<div class="sync-error">${escapeHtml(err.message)}</div>`;
  }
}

export function openShareQrModal(target) {
  activeShareTarget = target;
  activeShareTransport = 'auto';
  const titleEl = document.getElementById('shareQrTitle');
  if (titleEl) titleEl.innerHTML = `${iconSvg('qrCode', 18)} <span>Share subscription</span>`;
  document.getElementById('shareQrSub').textContent = target.title || '';
  const srcChk = document.getElementById('shareQrIncludeSource');
  // Subscription sharing by default; user explicitly opts in to share editable Astro source.
  if (srcChk) srcChk.checked = false;
  document.getElementById('shareQrSourceWrap').hidden = target.kind !== 'authored';
  document.getElementById('shareQrModal').showModal();
  loadShareQrPayload();
}

const AVATAR_PALETTE = ['#6366f1', '#0ea5e9', '#10b981', '#f59e0b', '#ec4899', '#8b5cf6', '#14b8a6', '#f97316'];

export function pickAvatarColor(seed) {
  const s = String(seed || 'O');
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
  return AVATAR_PALETTE[h % AVATAR_PALETTE.length];
}

export function buildIdentityAvatarHtml({ title, faviconUrl, siteKind, size = '', hasUpdate = false }) {
  const cleanTitle = String(title || '').trim();
  const initial = cleanTitle
    ? Array.from(cleanTitle)[0].toUpperCase()
    : siteKind === 'static_zip'
      ? '📦'
      : siteKind === 'rss_site'
        ? '📰'
        : '📖';
  const bg = pickAvatarColor(cleanTitle || siteKind);
  const spark = hasUpdate ? '<span class="sub-avatar-spark" title="Update available">✨</span>' : '';
  const sizeCls = size === 'lg' ? ' lg' : '';
  if (faviconUrl) {
    return `<div class="sub-avatar${sizeCls}" style="background:${bg};" data-fallback="${escapeHtml(initial)}"><img src="${escapeHtml(faviconUrl)}" alt="" loading="lazy" decoding="async" />${spark}</div>`;
  }
  return `<div class="sub-avatar${sizeCls}" style="background:${bg};"><span>${escapeHtml(initial)}</span>${spark}</div>`;
}

export function wireAvatarFallbacks(rootEl) {
  if (!rootEl) return;
  rootEl.querySelectorAll('.sub-avatar img').forEach((img) => {
    img.addEventListener('error', () => {
      const wrap = img.closest('.sub-avatar');
      const fallback = wrap?.dataset.fallback || '📖';
      img.remove();
      if (wrap && !wrap.querySelector('span:not(.sub-avatar-spark)')) {
        const sp = document.createElement('span');
        sp.textContent = fallback;
        wrap.prepend(sp);
      }
    }, { once: true });
  });
}

function formatPreviewBytes(bytes) {
  if (!bytes || bytes <= 0) return '';
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}

function formatPreviewDate(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleDateString([], { year: 'numeric', month: 'short', day: 'numeric' });
}

export function renderSubscriptionPreview(boxEl, stateObj) {
  if (!boxEl) return;
  if (!stateObj) {
    boxEl.hidden = true;
    boxEl.className = 'sub-preview-card';
    boxEl.innerHTML = '';
    return;
  }
  boxEl.hidden = false;
  if (stateObj.loading) {
    boxEl.className = 'sub-preview-card';
    boxEl.innerHTML = `
      <div class="sub-preview-head">
        <div class="sub-avatar" style="background:var(--surface-3);">🔍</div>
        <div style="flex:1;display:flex;flex-direction:column;gap:0.4rem;">
          <div class="skel-line lg"></div>
          <div class="skel-line sm"></div>
        </div>
      </div>
      <div class="sub">Checking site metadata…</div>`;
    return;
  }
  if (stateObj.error) {
    boxEl.className = 'sub-preview-card is-error';
    boxEl.innerHTML = `
      <div style="display:flex;align-items:center;gap:0.45rem;">
        <strong>⚠️ Could not preview link</strong>
      </div>
      <div class="sub" style="color:var(--fg-soft);">${escapeHtml(stateObj.error)}</div>`;
    return;
  }
  const p = stateObj.data;
  boxEl.className = 'sub-preview-card';
  const kindPill = p.site_kind === 'source_import'
    ? '<span class="author-source-pill">✍️ Editable Oru Source</span>'
    : p.site_kind === 'static_zip'
      ? '<span class="static-site-pill">📦 Static site (.zip)</span>'
      : p.site_kind === 'rss_site'
        ? '<span class="rss-site-pill">📰 RSS feed</span>'
        : '<span class="sub-badge">📖 Oru edition</span>';
  const langChip = p.language
    ? `<span class="lang-chip">${escapeHtml(p.language.toUpperCase())}${p.dir ? ` · ${escapeHtml(p.dir.toUpperCase())}` : ''}</span>`
    : '';
  const editionChip = p.edition ? `<span class="edition-chip">v${escapeHtml(p.edition)}</span>` : '';
  const dateText = formatPreviewDate(p.published_at);
  const sizeText = formatPreviewBytes(p.size_bytes);
  const metaParts = [
    p.author ? `By ${p.author}` : '',
    dateText ? `Updated ${dateText}` : '',
    sizeText,
    p.changelog || '',
  ].filter(Boolean);

  boxEl.innerHTML = `
    <div class="sub-preview-head">
      ${buildIdentityAvatarHtml({ title: p.title, faviconUrl: p.favicon_url, siteKind: p.site_kind })}
      <div style="flex:1;min-width:0;display:flex;flex-direction:column;gap:0.25rem;">
        <div class="sub-title-row">
          <strong dir="auto">${escapeHtml(p.title || 'Untitled')}</strong>
          ${kindPill}
          ${langChip}
          ${editionChip}
        </div>
        ${metaParts.length ? `<div class="sub-preview-meta">${metaParts.map((m) => `<span>${escapeHtml(m)}</span>`).join('<span>·</span>')}</div>` : ''}
      </div>
    </div>
    ${p.description ? `<p class="sub-preview-desc" dir="auto">${escapeHtml(p.description)}</p>` : ''}
  `;
  wireAvatarFallbacks(boxEl);
}

let scanPreviewSeq = 0;
let scanPreviewTimer = null;

async function fetchScanPreview(rawUrl) {
  const box = document.getElementById('scanQrPreview');
  const trimmed = String(rawUrl || '').trim();
  if (!trimmed) {
    renderSubscriptionPreview(box, null);
    return;
  }
  const seq = ++scanPreviewSeq;
  renderSubscriptionPreview(box, { loading: true });
  try {
    const data = await api('/api/subscriptions/preview', {
      method: 'POST',
      body: JSON.stringify({ source: trimmed }),
    });
    if (seq !== scanPreviewSeq) return;
    renderSubscriptionPreview(box, { data });
  } catch (err) {
    if (seq !== scanPreviewSeq) return;
    renderSubscriptionPreview(box, { error: err.message });
  }
}

function stopQrCamera() {
  if (qrScanTimer) {
    clearInterval(qrScanTimer);
    qrScanTimer = null;
  }
  if (qrCamStream) {
    qrCamStream.getTracks().forEach((t) => t.stop());
    qrCamStream = null;
  }
  const camBox = document.getElementById('scanQrCamBox');
  const video = document.getElementById('scanQrVideo');
  const startBtn = document.getElementById('scanQrStartCamBtn');
  const stopBtn = document.getElementById('scanQrStopCamBtn');
  if (video) video.srcObject = null;
  if (camBox) camBox.hidden = true;
  if (startBtn) startBtn.hidden = false;
  if (stopBtn) stopBtn.hidden = true;
}

async function startQrCamera() {
  const statusEl = document.getElementById('scanQrStatus');
  if (!navigator.mediaDevices?.getUserMedia) {
    statusEl.textContent = 'Camera is not available here — paste the link from your clipboard below.';
    return;
  }
  if (typeof window.BarcodeDetector !== 'function') {
    statusEl.textContent = 'Built-in camera QR scanning requires BarcodeDetector (supported on Android WebView/Chrome). You can scan with your phone camera or paste the link below.';
    return;
  }
  try {
    const detector = new window.BarcodeDetector({ formats: ['qr_code'] });
    qrCamStream = await navigator.mediaDevices.getUserMedia({
      video: { facingMode: { ideal: 'environment' } },
      audio: false,
    });
    const video = document.getElementById('scanQrVideo');
    video.srcObject = qrCamStream;
    await video.play();
    document.getElementById('scanQrCamBox').hidden = false;
    document.getElementById('scanQrStartCamBtn').hidden = true;
    document.getElementById('scanQrStopCamBtn').hidden = false;
    statusEl.textContent = 'Point your camera at an Oru Studio QR code…';

    qrScanTimer = setInterval(async () => {
      if (!video || video.readyState < 2) return;
      try {
        const hits = await detector.detect(video);
        const val = hits?.[0]?.rawValue?.trim();
        if (val) {
          stopQrCamera();
          document.getElementById('scanQrLinkInput').value = val;
          statusEl.textContent = '✓ QR code detected — importing…';
          await handleBookDeepLink(val, {
            autoUpdate: Boolean(document.getElementById('scanQrAutoUpdate')?.checked),
            receiveNow: false,
            closeModal: true,
          });
        }
      } catch {}
    }, 300);
  } catch (err) {
    stopQrCamera();
    statusEl.textContent = `Camera error: ${err.message}. You can paste the link below instead.`;
  }
}

export function openScanQrModal(prefill = '') {
  const dlg = document.getElementById('scanQrModal');
  const input = document.getElementById('scanQrLinkInput');
  const statusEl = document.getElementById('scanQrStatus');
  stopQrCamera();
  input.value = prefill;
  document.getElementById('scanQrAutoUpdate').checked = true;
  statusEl.textContent = '';
  renderSubscriptionPreview(document.getElementById('scanQrPreview'), null);
  dlg.showModal();
  input.focus();
  if (prefill.trim()) {
    void fetchScanPreview(prefill.trim());
  }
}

export async function handleBookDeepLink(rawLink, opts = {}) {
  const link = String(rawLink || '').trim();
  if (!link) return;
  const statusEl = document.getElementById('scanQrStatus');
  const setStatus = (msg) => {
    if (statusEl) statusEl.textContent = msg;
  };

  try {
    if (link.startsWith('oru://import-source')) {
      setStatus('Importing editable Oru source over LAN…');
      showToast('Importing editable Oru source over LAN…');
      const res = await api('/api/books/import-source', {
        method: 'POST',
        body: JSON.stringify({ source_link: link }),
      });
      if (opts.closeModal) {
        stopQrCamera();
        document.getElementById('scanQrModal')?.close();
      }
      await callbacks.reloadBooks(res.slug);
      callbacks.switchMode('notebook');
      showToast(`✅ Imported editable book "${res.title}" (${res.files_imported} files)`);
      return;
    }

    // Subscription link (`oru://subscribe?url=...`, HTTP/HTTPS, LAN, or local path)
    setStatus(opts.receiveNow ? 'Subscribing & downloading offline copy…' : 'Adding subscription…');
    const sub = await api('/api/subscriptions', {
      method: 'POST',
      body: JSON.stringify({
        source: link,
        auto_update: opts.autoUpdate === undefined ? true : Boolean(opts.autoUpdate),
        receive_now: Boolean(opts.receiveNow),
      }),
    });
    if (opts.closeModal) {
      stopQrCamera();
      document.getElementById('scanQrModal')?.close();
    }
    await callbacks.refreshSubscriptions({ silent: true });
    callbacks.switchMode('received');
    showToast(
      opts.receiveNow
        ? `✅ ${sub.title} downloaded (v${sub.installed_edition || 'latest'})`
        : `✅ Subscribed to ${sub.title}`
    );
  } catch (err) {
    setStatus(`Error: ${err.message}`);
    showToast(err.message);
  }
}

function initShareAndScanQrModals() {
  document.getElementById('closeShareQrBtn')?.addEventListener('click', () => {
    document.getElementById('shareQrModal')?.close();
  });
  document.getElementById('shareQrIncludeSource')?.addEventListener('change', () => {
    const checked = Boolean(document.getElementById('shareQrIncludeSource')?.checked);
    activeShareTransport = checked ? 'lan' : 'auto';
    loadShareQrPayload();
  });
  document.getElementById('shareQrTabLan')?.addEventListener('click', () => {
    activeShareTransport = 'lan';
    loadShareQrPayload();
  });
  document.getElementById('shareQrTabRemote')?.addEventListener('click', () => {
    const srcChk = document.getElementById('shareQrIncludeSource');
    if (srcChk?.checked) return;
    activeShareTransport = 'remote';
    loadShareQrPayload();
  });
  document.getElementById('shareQrOpenSettingsBtn')?.addEventListener('click', () => {
    void openRemoteLinkSettingsFromShare();
  });
  document.getElementById('copyShareQrLinkBtn')?.addEventListener('click', () => {
    navigator.clipboard?.writeText(document.getElementById('shareQrLinkCode')?.textContent || '');
    showToast('Copied book share link');
  });

  const scanDlg = document.getElementById('scanQrModal');
  const scanInput = document.getElementById('scanQrLinkInput');
  const closeScan = () => {
    stopQrCamera();
    if (scanPreviewTimer) clearTimeout(scanPreviewTimer);
    scanDlg?.close();
  };
  document.getElementById('closeScanQrBtn')?.addEventListener('click', closeScan);
  document.getElementById('scanQrCancelBtn')?.addEventListener('click', closeScan);
  scanDlg?.addEventListener('close', () => {
    stopQrCamera();
    if (scanPreviewTimer) clearTimeout(scanPreviewTimer);
  });
  document.getElementById('scanQrStartCamBtn')?.addEventListener('click', startQrCamera);
  document.getElementById('scanQrStopCamBtn')?.addEventListener('click', stopQrCamera);
  document.getElementById('scanQrPreviewBtn')?.addEventListener('click', () => {
    void fetchScanPreview(scanInput?.value || '');
  });
  scanInput?.addEventListener('paste', () => {
    setTimeout(() => void fetchScanPreview(scanInput.value), 30);
  });
  scanInput?.addEventListener('input', () => {
    if (scanPreviewTimer) clearTimeout(scanPreviewTimer);
    const val = scanInput.value.trim();
    if (!val) {
      renderSubscriptionPreview(document.getElementById('scanQrPreview'), null);
      return;
    }
    if (/^(https?:\/\/|oru:\/\/|\/)/i.test(val) && val.length >= 10) {
      scanPreviewTimer = setTimeout(() => void fetchScanPreview(val), 480);
    }
  });
  document.getElementById('scanQrPasteBtn')?.addEventListener('click', async () => {
    const statusEl = document.getElementById('scanQrStatus');
    try {
      const txt = (await navigator.clipboard.readText()).trim();
      if (!txt) {
        statusEl.textContent = 'Clipboard is empty.';
        return;
      }
      scanInput.value = txt;
      statusEl.textContent = 'Pasted link — loading preview…';
      await fetchScanPreview(txt);
      statusEl.textContent = '';
    } catch {
      statusEl.textContent = 'Clipboard read blocked — press Ctrl+V (or long-press Paste) inside the input box.';
      scanInput?.focus();
    }
  });
  document.getElementById('scanQrForm')?.addEventListener('submit', async (e) => {
    e.preventDefault();
    const val = document.getElementById('scanQrLinkInput').value.trim();
    if (!val) return;
    await handleBookDeepLink(val, {
      autoUpdate: Boolean(document.getElementById('scanQrAutoUpdate')?.checked),
      receiveNow: false,
      closeModal: true,
    });
  });
  document.getElementById('scanQrReceiveNowBtn')?.addEventListener('click', async () => {
    const val = document.getElementById('scanQrLinkInput').value.trim();
    if (!val) {
      document.getElementById('scanQrLinkInput')?.focus();
      return;
    }
    await handleBookDeepLink(val, {
      autoUpdate: Boolean(document.getElementById('scanQrAutoUpdate')?.checked),
      receiveNow: true,
      closeModal: true,
    });
  });
}

function collectDescendantSlugs(entries, rootSlug) {
  const blocked = new Set([rootSlug]);
  let changed = true;
  while (changed) {
    changed = false;
    for (const e of entries) {
      if (e.parent_slug && blocked.has(e.parent_slug) && !blocked.has(e.slug)) {
        blocked.add(e.slug);
        changed = true;
      }
    }
  }
  return blocked;
}

function buildIndentedParentOptions(entries, excludedSlugs) {
  const allowed = entries.filter((e) => !excludedSlugs.has(e.slug));
  const bySlug = new Map(allowed.map((e) => [e.slug, e]));
  const kids = new Map();
  for (const e of allowed) {
    if (e.parent_slug && e.parent_slug !== e.slug && bySlug.has(e.parent_slug)) {
      if (!kids.has(e.parent_slug)) kids.set(e.parent_slug, []);
      kids.get(e.parent_slug).push(e);
    }
  }
  const roots = allowed.filter((e) => !e.parent_slug || !bySlug.has(e.parent_slug));
  const ordered = [];
  const visited = new Set();
  const visit = (node, depth) => {
    if (visited.has(node.slug)) return;
    visited.add(node.slug);
    ordered.push({ node, depth });
    for (const c of kids.get(node.slug) || []) visit(c, depth + 1);
  };
  for (const r of roots) visit(r, 0);
  for (const e of allowed) visit(e, 0);
  return ordered;
}

export function openTopicModal(entry = null, opts = {}) {
  if (!requireBook()) return;
  const isEdit = Boolean(entry);
  const defaultParent = !isEdit && opts.defaultParentSlug ? opts.defaultParentSlug : '';
  const parentObj = defaultParent ? (state.book.entries || []).find((e) => e.slug === defaultParent) : null;

  document.getElementById('topicModalHeading').textContent = isEdit
    ? 'Edit Topic Settings'
    : parentObj
      ? `Create Child Topic under "${parentObj.title}"`
      : 'Create New Topic';
  document.getElementById('tmEditSlug').value = isEdit ? entry.slug : '';
  document.getElementById('tmTitle').value = isEdit ? entry.title : '';
  document.getElementById('tmIcon').value = isEdit ? entry.icon || '📓' : parentObj ? '↳' : '📓';
  document.getElementById('tmLocale').value = isEdit
    ? entry.locale || 'en'
    : opts.defaultLocale || state.book.meta.default_locale || 'en';
  document.getElementById('tmTags').value = isEdit ? (entry.tags || []).join(', ') : '';
  document.getElementById('tmDeleteTopicBtn').hidden = !isEdit;

  const folders = state.book.meta.folders?.length ? state.book.meta.folders : ['Journal', 'Projects', 'Ideas'];
  const fSel = document.getElementById('tmFolder');
  fSel.innerHTML =
    '<option value="">(No Folder)</option>' +
    folders.map((f) => `<option value="${escapeHtml(f)}">${escapeHtml(f)}</option>`).join('');
  fSel.value = isEdit
    ? entry.folder || ''
    : typeof opts.defaultFolder === 'string'
      ? opts.defaultFolder
      : state.activeFolder !== 'All' && state.activeFolder !== 'Pinned'
        ? state.activeFolder
        : folders[0] || '';

  const pSel = document.getElementById('tmParent');
  const excluded = isEdit ? collectDescendantSlugs(state.book.entries || [], entry.slug) : new Set();
  const orderedParents = buildIndentedParentOptions(state.book.entries || [], excluded);
  pSel.innerHTML =
    '<option value="">(Top-level Topic)</option>' +
    orderedParents
      .map(({ node, depth }) => {
        const indent = depth > 0 ? `${'— '.repeat(Math.min(depth, 4))}` : '';
        return `<option value="${escapeHtml(node.slug)}">${indent}${escapeHtml(node.icon)} ${escapeHtml(node.title)}</option>`;
      })
      .join('');
  pSel.value = isEdit ? entry.parent_slug || '' : defaultParent;

  selectedTopicColor = (isEdit && entry.color) || TOPIC_COLORS[0];
  const sw = document.getElementById('tmColorSwatches');
  sw.innerHTML = '';
  for (const col of TOPIC_COLORS) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = `swatch-btn ${col === selectedTopicColor ? 'active' : ''}`;
    b.style.background = col;
    b.addEventListener('click', () => {
      selectedTopicColor = col;
      sw.querySelectorAll('.swatch-btn').forEach((x) => x.classList.toggle('active', x === b));
    });
    sw.appendChild(b);
  }

  document.getElementById('topicModal').showModal();
  document.getElementById('tmTitle').focus();
}

export function openMoveMessageModal(msgId) {
  if (!state.book) return;
  state.moveMsgId = msgId;
  const sel = document.getElementById('moveTargetSelect');
  const targets = (state.book.entries || []).filter((e) => e.slug !== state.entrySlug);
  if (!targets.length) {
    showToast('Create another topic first to move notes.');
    return;
  }
  sel.innerHTML = targets
    .map((e) => `<option value="${escapeHtml(e.slug)}">${escapeHtml(e.icon)} ${escapeHtml(e.title)}</option>`)
    .join('');
  document.getElementById('moveMsgModal').showModal();
}

export function showContextMenu(x, y, actions) {
  const cm = document.getElementById('contextMenu');
  cm.innerHTML = '';
  for (const act of actions) {
    const btn = document.createElement('button');
    btn.type = 'button';
    if (act.danger) btn.className = 'danger';
    btn.textContent = act.label;
    btn.addEventListener('click', async (ev) => {
      ev.stopPropagation();
      cm.hidden = true;
      await act.onClick();
    });
    cm.appendChild(btn);
  }
  cm.style.left = `${Math.min(x, window.innerWidth - 200)}px`;
  cm.style.top = `${Math.min(y, window.innerHeight - 240)}px`;
  cm.hidden = false;
}

export function openCommandPalette() {
  const dlg = document.getElementById('paletteModal');
  const inp = document.getElementById('paletteInput');
  inp.value = '';
  dlg.showModal();
  inp.focus();
  renderPaletteResults();
}

async function renderPaletteResults() {
  const q = (document.getElementById('paletteInput').value || '').trim();
  const box = document.getElementById('paletteResults');
  box.innerHTML = '';

  const quickCommands = [
    { icon: '➕', title: 'New Topic', sub: 'Create a new topic or diary stream', run: () => openTopicModal(null) },
    { icon: '📚', title: 'Switch Book Vault', sub: 'Open or create another .oru notebook', run: () => openVaultModal() },
    { icon: '📅', title: 'Open Daily Journal & Calendar', sub: 'View thoughts grouped by day', run: () => callbacks.switchMode('journal') },
    { icon: '🗂️', title: 'Open Media & Voice Vault', sub: 'Browse all voice memos, photos & files', run: () => callbacks.switchMode('media') },
    { icon: '📖', title: 'Preview Compiled .oru Book', sub: 'Build & inspect inside Built-in Oru Viewer', run: () => callbacks.switchMode('viewer') },
    { icon: '🚀', title: 'Publish New Read-Only Release', sub: 'Build & release a new version for local/network subscribers', run: () => callbacks.openQuickPublishModal() },
    { icon: '🧭', title: 'Explore & Calm Unified Stream', sub: 'Read across all followed sites with transparent local Lenses (w₂ = 0)', run: () => callbacks.openExploreTab?.('stream') },
    { icon: '🌐', title: 'Browse Open Catalogs & Author Webring', sub: 'Discover independent websites, .oru books & import/export reading shelves', run: () => callbacks.openExploreTab?.('catalogs') },
    { icon: '🔎', title: 'Global Offline Search', sub: 'Search across Notebooks, Feeds, installed .oru Books & Saved', run: () => callbacks.openExploreTab?.('search') },
    { icon: '📥', title: 'Subscriptions & Offline Library', sub: 'Follow websites & books, check for updates, or read offline copies', run: () => callbacks.switchMode('received') },
    { icon: '📦', title: 'Upload Static Site (.zip / .oru)', sub: 'Host & read a compiled static website archive offline', run: () => callbacks.openUploadStaticSitePanel?.() },
    { icon: '🔖', title: 'Open Saved', sub: 'Personal bookmark & clipping archive — offline articles, quotes, book pages & memos', run: () => callbacks.switchMode('saved') },
    { icon: '📷', title: 'Scan QR / Paste Link', sub: 'Preview and subscribe to any website, QR code, or oru:// link', run: () => openScanQrModal() },
    { icon: '🔄', title: 'Check All Subscriptions for Updates', sub: 'Check feeds for newer offline editions', run: () => { callbacks.switchMode('received'); callbacks.checkAllSubscriptionsNow(); } },
    { icon: '☁️', title: 'Publish & Delta Sync Settings', sub: 'Export .oru + incremental sync + LAN Read-Only Share', run: () => callbacks.switchMode('publish') },
    { icon: '⏳', title: 'View Upcoming Scheduled Notes', sub: 'Open the Journal upcoming queue', run: () => callbacks.viewUpcomingQueue() },
    { icon: '🕒', title: 'Schedule / Backdate Current Note', sub: 'Pick a past or future date for the composer', run: () => callbacks.openScheduleModal() },
    { icon: '⏻', title: 'Quit Oru Studio', sub: 'Stop the local service and close the app', run: () => callbacks.quitStudio() },
  ];

  const rows = [];

  if (!q) {
    for (const e of (state.book?.entries || []).slice(0, 8)) {
      rows.push({
        icon: e.icon || '📓',
        title: e.title,
        sub: `${e.folder || 'Topic'} · ${e.messages?.length ?? e.message_count ?? 0} notes`,
        badge: 'Topic',
        run: () => callbacks.jumpToTopic(e.slug),
      });
    }
    for (const c of quickCommands) {
      rows.push({ ...c, badge: 'Command' });
    }
  } else {
    const ql = q.toLowerCase();
    for (const c of quickCommands) {
      if (c.title.toLowerCase().includes(ql) || c.sub.toLowerCase().includes(ql)) {
        rows.push({ ...c, badge: 'Command' });
      }
    }
    try {
      const gres = await api(`/api/search/global?q=${encodeURIComponent(q)}&limit=24`);
      for (const h of gres.results || []) {
        const badge =
          h.scope === 'notebook'
            ? 'Notebook'
            : h.scope === 'feed'
              ? 'Feed'
              : h.scope === 'book'
                ? '.oru Book'
                : 'Saved';
        rows.push({
          icon: h.icon || '📄',
          title: h.title,
          sub: `${h.subtitle}${h.snippet ? ` — ${h.snippet}` : ''}`,
          badge,
          run: () => callbacks.openGlobalSearchHit?.(h),
        });
      }
    } catch {
      if (state.book) {
        try {
          const hits = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/search?q=${encodeURIComponent(q)}`);
          for (const h of hits) {
            rows.push({
              icon: h.entry_icon || '📓',
              title: h.entry_title,
              sub: h.snippet || h.folder || '',
              badge: h.kind === 'topic' ? 'Topic' : 'Note',
              run: () => callbacks.jumpToTopic(h.entry_slug, h.message_id),
            });
          }
        } catch {}
      }
    }
  }

  if (!rows.length) {
    box.innerHTML = '<div class="muted" style="padding:1rem;text-align:center;">No matching topics, notes, or commands.</div>';
    return;
  }

  rows.forEach((r, idx) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `palette-item ${idx === 0 ? 'active' : ''}`;
    btn.innerHTML = `
      <div class="palette-item-main">
        <strong>${escapeHtml(r.icon)} ${escapeHtml(r.title)}</strong>
        <span>${escapeHtml(r.sub)}</span>
      </div>
      <span class="sub">${escapeHtml(r.badge)}</span>
    `;
    btn.addEventListener('click', () => {
      document.getElementById('paletteModal').close();
      r.run();
    });
    box.appendChild(btn);
  });
}
