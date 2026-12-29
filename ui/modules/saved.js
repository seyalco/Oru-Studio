// 🔖 Saved — personal, cache-immortal Saved Messages archive (articles, threads,
// quotes, book pages, quick memos) with offline reader, tags, copy-to-topic and
// a combined view of starred authored notes.

import {
  api,
  escapeHtml,
  formatLocalDateTime,
  formatRelativeTime,
  showConfirmDialog,
  showToast,
} from './api.js';
import { state } from './state.js';

let callbacks = {};
let savedData = { items: [], tags: [], sources: [], total: 0, saved_keys: [] };
let savedKeySet = new Set();
let readerItemId = null;
let readerFontScale = 1;
let activeKind = 'all';
let activeTag = '';
let activeSource = '';
let searchQuery = '';
let starredNotes = [];
let starredNotesLoaded = false;
let editItemId = null;
let promoteItemId = null;

const KIND_META = {
  article: { icon: '📝', label: 'Article' },
  thread: { icon: '🧵', label: 'Thread' },
  book_page: { icon: '📖', label: 'Book Page' },
  quote: { icon: '✂️', label: 'Quote' },
  memo: { icon: '💬', label: 'Memo' },
};

function kindMeta(kind) {
  return KIND_META[kind] || { icon: '🔖', label: kind || 'Saved' };
}

function stripHtml(html) {
  const s = String(html || '');
  if (!s) return '';
  try {
    const div = document.createElement('div');
    div.innerHTML = s;
    return (div.textContent || div.innerText || '').replace(/\s+/g, ' ').trim();
  } catch {
    return s.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();
  }
}

function parseTags(raw) {
  const seen = new Set();
  const out = [];
  for (const part of String(raw || '').split(/[\s,،\n]+/)) {
    const tag = part.trim().replace(/^#+/, '').trim().slice(0, 40);
    if (!tag) continue;
    const key = tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(tag);
  }
  return out;
}

function findItem(id) {
  return (savedData.items || []).find((i) => i.id === id) || null;
}

function savedTimeLabel(iso) {
  if (!iso) return '';
  return formatRelativeTime(iso);
}

export function getSavedKeys() {
  return savedKeySet;
}

export function isKeySaved(key) {
  return Boolean(key && savedKeySet.has(key));
}

function updateSavedBadge() {
  const badge = document.getElementById('savedCountBadge');
  const count = Number(savedData.total || savedData.items?.length || 0);
  if (!badge) return;
  if (count > 0) {
    badge.hidden = false;
    badge.textContent = count > 999 ? '999+' : String(count);
  } else {
    badge.hidden = true;
    badge.textContent = '';
  }
  const headerCount = document.getElementById('savedHeaderCount');
  if (headerCount) {
    const items = savedData.items || [];
    const mediaCount = items.reduce((n, i) => n + (i.media_files?.length || 0), 0);
    headerCount.textContent = `${items.length} item${items.length === 1 ? '' : 's'}${mediaCount ? ` · ${mediaCount} cached media` : ''}`;
  }
}

export async function refreshSaved({ silent = true } = {}) {
  try {
    const data = await api('/api/saved');
    savedData = {
      items: data?.items || [],
      tags: data?.tags || [],
      sources: data?.sources || [],
      total: data?.total ?? (data?.items?.length || 0),
      saved_keys: data?.saved_keys || [],
    };
    savedKeySet = new Set(savedData.saved_keys);
    updateSavedBadge();
    if (state.activeMode === 'saved') {
      if (readerItemId && !findItem(readerItemId)) readerItemId = null;
      renderSavedView();
    }
    return savedData;
  } catch (err) {
    if (!silent) showToast(`Could not load Saved: ${err.message}`);
    return null;
  }
}

function renderSavedKindFilters() {
  const box = document.getElementById('savedKindFilters');
  if (!box) return;
  const items = savedData.items || [];
  const count = (k) => items.filter((i) => i.kind === k).length;
  const filters = [
    ['all', 'All', items.length],
    ['article', '📝 Articles', count('article')],
    ['thread', '🧵 Threads', count('thread')],
    ['book_page', '📖 Book Pages', count('book_page')],
    ['quote', '✂️ Quotes', count('quote')],
    ['memo', '💬 Memos', count('memo')],
    ['starred', '⭐ My Starred Notes', null],
  ];
  box.innerHTML = filters
    .map(([key, label, n]) => `
      <button type="button" class="cat-pill ${activeKind === key ? 'active' : ''}" data-skfilter="${key}">
        ${escapeHtml(label)}${n === null ? '' : ` (${n})`}
      </button>`)
    .join('');
}

function renderSavedSourceFilter() {
  const sel = document.getElementById('savedSourceFilter');
  if (!sel) return;
  const sources = savedData.sources || [];
  if (activeSource && !sources.some((s) => s.key === activeSource)) activeSource = '';
  sel.innerHTML = `<option value="">All sources</option>${sources
    .map((s) => `<option value="${escapeHtml(s.key)}">${escapeHtml(s.label)} (${s.count})</option>`)
    .join('')}`;
  sel.value = activeSource;
}

function renderSavedTagFilters() {
  const box = document.getElementById('savedTagFilters');
  if (!box) return;
  const tags = savedData.tags || [];
  if (!tags.length) {
    box.innerHTML = '';
    box.hidden = true;
    return;
  }
  box.hidden = false;
  box.innerHTML =
    `<button type="button" class="chip-btn ${!activeTag ? 'active' : ''}" data-stagfilter="">All tags</button>` +
    tags
      .map((t) => `<button type="button" class="chip-btn ${activeTag.toLowerCase() === t.toLowerCase() ? 'active' : ''}" data-stagfilter="${escapeHtml(t)}">#${escapeHtml(t)}</button>`)
      .join('');
}

function filteredSavedItems() {
  const q = searchQuery.trim().toLowerCase();
  const tag = activeTag.trim().replace(/^#+/, '').toLowerCase();
  return (savedData.items || []).filter((item) => {
    if (activeKind !== 'all' && activeKind !== 'starred' && item.kind !== activeKind) return false;
    if (tag && !(item.tags || []).some((t) => t.toLowerCase() === tag)) return false;
    if (activeSource) {
      const sourceSub = item.source_sub_id ? `sub:${item.source_sub_id}` : '';
      const sourceBook = item.source_book_slug ? `book:${item.source_book_slug}` : '';
      const sourceUrl = item.source_site_url ? `url:${item.source_site_url}` : '';
      const sourceSite = item.source_site_title ? `site:${item.source_site_title}` : '';
      if (![sourceSub, sourceBook, sourceUrl, sourceSite, 'other'].includes(activeSource)) return false;
    }
    if (q) {
      const hay = [
        item.title,
        item.summary,
        item.note,
        item.quote_text || '',
        stripHtml(item.content_html),
        (item.tags || []).join(' '),
        item.source_site_title || '',
      ]
        .join(' ')
        .toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
}

function savedCardHtml(item) {
  const meta = kindMeta(item.kind);
  const pinned = Boolean(item.pinned);
  const quote = String(item.quote_text || '').trim();
  const summary = String(item.summary || '').trim() || stripHtml(item.content_html).slice(0, 300);
  const note = String(item.note || '').trim();
  const tags = (item.tags || [])
    .slice(0, 12)
    .map((t) => `<button type="button" class="topic-pill saved-card-tag" data-stagfilter="${escapeHtml(t)}">#${escapeHtml(t)}</button>`)
    .join('');
  const sourceLabel = item.source_site_title || item.source_book_slug || item.source_site_url || 'Saved';
  const favicon = item.source_favicon_url
    ? `<img class="saved-favicon" src="${escapeHtml(item.source_favicon_url)}" alt="" loading="lazy" />`
    : `<span class="saved-favicon saved-favicon-emoji" aria-hidden="true">${meta.icon}</span>`;
  const openLabel = item.kind === 'book_page' ? '📖 Open page' : '📖 Read offline';
  const listAction = item.kind === 'book_page' ? 'open-page' : 'open';
  return `
    <article class="saved-card ${pinned ? 'is-pinned' : ''}" data-saved-card="${escapeHtml(item.id)}" dir="auto">
      <div class="saved-card-top">
        <div class="saved-card-identity">
          ${favicon}
          <div class="saved-card-heading">
            <div class="saved-card-title-row">
              <strong class="saved-card-title">${pinned ? '📌 ' : ''}${escapeHtml(item.title || 'Saved item')}</strong>
              <span class="edition-chip">${meta.icon} ${escapeHtml(meta.label)}</span>
            </div>
            <div class="saved-card-meta">
              <span>${escapeHtml(sourceLabel)}</span>
              ${item.saved_at ? `<span>·</span><span title="${escapeHtml(formatLocalDateTime(item.saved_at))}">${escapeHtml(savedTimeLabel(item.saved_at))}</span>` : ''}
              ${item.published_at ? `<span>·</span><span>${escapeHtml(String(item.published_at).slice(0, 10))}</span>` : ''}
              ${(item.media_files || []).length ? `<span>·</span><span>🖼️ ${item.media_files.length} cached</span>` : ''}
            </div>
          </div>
        </div>
        <time class="viewer-feed-time" title="${escapeHtml(item.saved_at || '')}">${escapeHtml(savedTimeLabel(item.saved_at))}</time>
      </div>
      ${quote ? `<blockquote class="saved-quote-preview" dir="auto">“${escapeHtml(quote)}”</blockquote>` : ''}
      ${!quote && summary ? `<p class="viewer-feed-summary saved-card-summary" dir="auto">${escapeHtml(summary.slice(0, 360))}</p>` : ''}
      ${note ? `<div class="saved-note-preview" dir="auto"><span aria-hidden="true">📝</span><span>${escapeHtml(note.slice(0, 260))}</span></div>` : ''}
      ${tags ? `<div class="feed-tags saved-card-tags">${tags}</div>` : ''}
      <div class="saved-card-actions">
        <button type="button" class="primary-btn compact-btn" data-saved-action="${listAction}" data-saved-id="${escapeHtml(item.id)}">${openLabel}</button>
        <button type="button" class="ghost-btn compact-btn" data-saved-action="promote" data-saved-id="${escapeHtml(item.id)}">📤 Copy to Topic…</button>
        <button type="button" class="ghost-btn compact-btn" data-saved-action="edit" data-saved-id="${escapeHtml(item.id)}">🏷 Edit note &amp; tags</button>
        <button type="button" class="ghost-btn compact-btn ${pinned ? 'active-pill' : ''}" data-saved-action="pin" data-saved-id="${escapeHtml(item.id)}">${pinned ? '📌 Unpin' : '📌 Pin'}</button>
        <button type="button" class="ghost-btn compact-btn danger" data-saved-action="remove" data-saved-id="${escapeHtml(item.id)}">🗑 Remove</button>
      </div>
    </article>`;
}

function renderStarredNotes() {
  const listEl = document.getElementById('savedList');
  if (!listEl) return;
  const q = searchQuery.trim().toLowerCase();
  const notes = (starredNotes || []).filter((n) => {
    if (!q) return true;
    return `${n.body || ''} ${n.entry_title || ''} ${n.book_title || ''}`.toLowerCase().includes(q);
  });
  if (!starredNotesLoaded) {
    listEl.innerHTML = '<div class="feed-empty-state"><div style="font-size:1.6rem;">⭐</div><span class="sub">Loading starred notes…</span></div>';
    return;
  }
  if (!notes.length) {
    listEl.innerHTML = '<div class="feed-empty-state"><div style="font-size:1.85rem;">⭐</div><strong>No starred notes yet</strong><span class="sub">Star any note in your authored topics (☆) and it will appear here for quick access.</span></div>';
    return;
  }
  listEl.innerHTML = notes
    .map((n) => `
      <article class="saved-card starred-note-card" data-starred-card="${escapeHtml(n.message_id)}" dir="auto">
        <div class="saved-card-top">
          <div class="saved-card-identity">
            <span class="saved-favicon saved-favicon-emoji" aria-hidden="true">${escapeHtml(n.entry_icon || '📓')}</span>
            <div class="saved-card-heading">
              <div class="saved-card-title-row">
                <strong class="saved-card-title">⭐ ${escapeHtml(n.entry_title || 'Topic')}</strong>
                <span class="edition-chip">${escapeHtml(n.book_title || n.book_slug || 'Book')}</span>
              </div>
              <div class="saved-card-meta">
                <span>${escapeHtml(n.folder || 'Topic')}</span>
                <span>·</span>
                <span title="${escapeHtml(n.updated_at || '')}">${escapeHtml(formatRelativeTime(n.updated_at || n.created_at))}</span>
                <span>·</span>
                <span>${escapeHtml(n.kind || 'note')}</span>
              </div>
            </div>
          </div>
          <time class="viewer-feed-time" title="${escapeHtml(formatLocalDateTime(n.updated_at || n.created_at))}">${escapeHtml(formatRelativeTime(n.updated_at || n.created_at))}</time>
        </div>
        <p class="viewer-feed-summary saved-card-summary" dir="auto">${escapeHtml((n.body || '').slice(0, 420))}</p>
        <div class="saved-card-actions">
          <button type="button" class="primary-btn compact-btn" data-saved-action="open-starred" data-book-slug="${escapeHtml(n.book_slug)}" data-entry-slug="${escapeHtml(n.entry_slug)}" data-message-id="${escapeHtml(n.message_id)}">💬 Jump to note</button>
        </div>
      </article>`)
    .join('');
}

function renderSavedList() {
  updateSavedBadge();
  renderSavedKindFilters();
  renderSavedSourceFilter();
  renderSavedTagFilters();
  const listEl = document.getElementById('savedList');
  if (!listEl) return;
  if (activeKind === 'starred') {
    renderStarredNotes();
    if (!starredNotesLoaded) {
      void api('/api/saved/starred-notes')
        .then((notes) => {
          starredNotes = Array.isArray(notes) ? notes : [];
          starredNotesLoaded = true;
          if (state.activeMode === 'saved' && activeKind === 'starred' && !readerItemId) renderStarredNotes();
        })
        .catch((err) => {
          starredNotes = [];
          starredNotesLoaded = true;
          renderStarredNotes();
          showToast(`Could not load starred notes: ${err.message}`);
        });
    }
    return;
  }
  const filtered = filteredSavedItems();
  if (!savedData.items.length) {
    listEl.innerHTML = `
      <div class="feed-empty-state saved-empty-state">
        <div style="font-size:2rem;">🔖</div>
        <strong>Your Saved archive is empty</strong>
        <span class="sub">Tap 🔖 on any Feed post, save a quote from an offline article, save a 📖 Book page, or write a quick memo above.</span>
      </div>`;
    return;
  }
  if (!filtered.length) {
    listEl.innerHTML = `
      <div class="feed-empty-state saved-empty-state">
        <div style="font-size:1.75rem;">🔍</div>
        <strong>No matching saved items</strong>
        <span class="sub">Try clearing the search, type filter, tag, or source dropdown.</span>
        <button type="button" class="ghost-btn compact-btn" id="savedClearFiltersBtn">Clear filters</button>
      </div>`;
    document.getElementById('savedClearFiltersBtn')?.addEventListener('click', () => {
      activeKind = 'all';
      activeTag = '';
      activeSource = '';
      searchQuery = '';
      const inp = document.getElementById('savedSearchInput');
      if (inp) inp.value = '';
      renderSavedList();
    });
    return;
  }
  listEl.innerHTML = filtered.map(savedCardHtml).join('');
}

function openSavedReader(id) {
  readerItemId = id;
  readerFontScale = 1;
  renderSavedView();
}

function closeSavedReader() {
  readerItemId = null;
  renderSavedView();
}

function renderSavedReader(id) {
  const host = document.getElementById('savedReader');
  if (!host) return;
  const item = findItem(id);
  if (!item) {
    readerItemId = null;
    host.hidden = true;
    const listEl = document.getElementById('savedListView');
    if (listEl) listEl.hidden = false;
    renderSavedList();
    return;
  }
  const meta = kindMeta(item.kind);
  const dir = item.dir === 'rtl' ? 'rtl' : (item.dir === 'ltr' ? 'ltr' : 'auto');
  const scale = Math.max(0.85, Math.min(1.4, readerFontScale));
  const quote = String(item.quote_text || '').trim();
  const note = String(item.note || '');
  const tagsValue = (item.tags || []).map((t) => `#${t}`).join(', ');
  const sourceLabel = item.source_site_title || item.source_book_slug || item.source_site_url || 'Saved';
  const timeText = item.published_at ? formatLocalDateTime(item.published_at) : (item.saved_at ? formatLocalDateTime(item.saved_at) : '');
  const favicon = item.source_favicon_url
    ? `<img class="saved-favicon" src="${escapeHtml(item.source_favicon_url)}" alt="" />`
    : `<span class="saved-favicon saved-favicon-emoji">${meta.icon}</span>`;
  const contentHtml = String(item.content_html || '').trim();
  const fallbackText = String(item.summary || item.quote_text || item.note || '').trim();
  host.innerHTML = `
    <div class="saved-reader-inner" dir="${dir}">
      <header class="feed-article-toolbar saved-reader-toolbar">
        <button type="button" class="ghost-btn compact-btn" id="savedReaderBackBtn">← Saved</button>
        <div class="row-gap">
          <button type="button" class="ghost-btn compact-btn" id="savedReaderSmallerBtn" title="Smaller text">A−</button>
          <button type="button" class="ghost-btn compact-btn" id="savedReaderLargerBtn" title="Larger text">A+</button>
        </div>
        <div class="row-gap" style="flex-wrap:wrap;">
          ${item.kind === 'book_page' ? '<button type="button" class="ghost-btn compact-btn" id="savedReaderOpenPageBtn">📖 Open page</button>' : ''}
          <button type="button" class="ghost-btn compact-btn" id="savedReaderPromoteBtn">📤 Copy to Topic…</button>
          <button type="button" class="ghost-btn compact-btn ${item.pinned ? 'active-pill' : ''}" id="savedReaderPinBtn">${item.pinned ? '📌 Unpin' : '📌 Pin'}</button>
        </div>
      </header>
      <article class="feed-article-card saved-reader-card">
        <div class="feed-article-meta">
          <span>${meta.icon} ${escapeHtml(meta.label)}</span>
          <span>·</span>
          <span>${favicon} ${escapeHtml(sourceLabel)}</span>
          ${timeText ? `<span>·</span><span title="${escapeHtml(timeText)}">${escapeHtml(formatRelativeTime(item.published_at || item.saved_at))}</span>` : ''}
        </div>
        <div class="saved-reader-title-row">
          <h1 dir="auto">${escapeHtml(item.title || 'Saved item')}</h1>
          <button type="button" class="ghost-btn compact-btn" id="savedReaderEditBtn">🏷 Edit note &amp; tags</button>
        </div>
        ${(item.tags || []).length ? `<div class="feed-tags" style="margin-block-end:0.7rem;">${(item.tags || []).map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`).join('')}</div>` : ''}
        ${quote ? `<blockquote class="saved-reader-quote" dir="auto">“${escapeHtml(quote)}”</blockquote>` : ''}
        <div class="feed-article-content saved-reader-content" id="savedReaderContent" style="font-size:${scale}rem" dir="${dir}">
          ${contentHtml || `<p dir="auto">${escapeHtml(fallbackText || 'No cached content.')}</p>`}
        </div>
        <div class="saved-reader-note-editor">
          <h4 style="margin:0;">📝 My personal note &amp; tags</h4>
          <textarea id="savedReaderNote" rows="3" maxlength="8000" dir="auto" placeholder="Add a private note, thought, or summary…">${escapeHtml(note)}</textarea>
          <div class="saved-reader-note-row">
            <input id="savedReaderTags" type="text" dir="auto" placeholder="#tags, comma separated" value="${escapeHtml(tagsValue)}" />
            <button type="button" class="primary-btn compact-btn" id="savedReaderSaveNoteBtn">💾 Save note &amp; tags</button>
            <span id="savedReaderNoteStatus" class="sub"></span>
          </div>
        </div>
        <div class="feed-article-foot">
          ${item.original_url ? `<a class="ghost-btn compact-btn" href="${escapeHtml(item.original_url)}" target="_blank" rel="noopener noreferrer">🌐 Open original</a>` : '<span></span>'}
          <span class="sub">📴 Stored in <code>.oru-saved/</code> with its media — safe even if site caches are cleared.</span>
        </div>
      </article>
    </div>`;

  document.getElementById('savedReaderBackBtn')?.addEventListener('click', closeSavedReader);
  document.getElementById('savedReaderSmallerBtn')?.addEventListener('click', () => {
    readerFontScale = Math.max(0.85, readerFontScale - 0.1);
    renderSavedReader(id);
  });
  document.getElementById('savedReaderLargerBtn')?.addEventListener('click', () => {
    readerFontScale = Math.min(1.4, readerFontScale + 0.1);
    renderSavedReader(id);
  });
  document.getElementById('savedReaderOpenPageBtn')?.addEventListener('click', () => {
    void callbacks.openSavedBookPage?.(item);
  });
  document.getElementById('savedReaderPromoteBtn')?.addEventListener('click', () => void openPromoteModal(id));
  document.getElementById('savedReaderPinBtn')?.addEventListener('click', () => void togglePin(id));
  document.getElementById('savedReaderEditBtn')?.addEventListener('click', () => openEditModal(id));
  document.getElementById('savedReaderSaveNoteBtn')?.addEventListener('click', async (ev) => {
    ev.currentTarget.disabled = true;
    const statusEl = document.getElementById('savedReaderNoteStatus');
    if (statusEl) statusEl.textContent = 'Saving…';
    try {
      const updated = await api(`/api/saved/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body: JSON.stringify({
          note: document.getElementById('savedReaderNote')?.value || '',
          tags: parseTags(document.getElementById('savedReaderTags')?.value || ''),
        }),
      });
      await refreshSaved({ silent: true });
      renderSavedReader(updated.id);
      showToast('💾 Saved note & tags updated');
      const newStatus = document.getElementById('savedReaderNoteStatus');
      if (newStatus) newStatus.textContent = '✓ Saved';
    } catch (err) {
      if (statusEl) statusEl.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    } finally {
      ev.currentTarget.disabled = false;
    }
  });
}

export function renderSavedView() {
  const listView = document.getElementById('savedListView');
  const reader = document.getElementById('savedReader');
  if (!listView || !reader) return;
  if (readerItemId) {
    listView.hidden = true;
    reader.hidden = false;
    renderSavedReader(readerItemId);
  } else {
    listView.hidden = false;
    reader.hidden = true;
    renderSavedList();
  }
}

async function togglePin(id) {
  const item = findItem(id);
  if (!item) return;
  try {
    await api(`/api/saved/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify({ pinned: !item.pinned }),
    });
    await refreshSaved({ silent: true });
    showToast(item.pinned ? 'Unpinned' : '📌 Pinned to top');
  } catch (err) {
    showToast(err.message);
  }
}

async function removeSaved(id) {
  const item = findItem(id);
  const ok = await showConfirmDialog(
    'Remove from Saved?',
    `"${item?.title || 'This item'}" and any media only it uses will be removed from your personal Saved archive.`,
    'Remove',
    true
  );
  if (!ok) return;
  try {
    await api(`/api/saved/${encodeURIComponent(id)}`, { method: 'DELETE' });
    if (readerItemId === id) readerItemId = null;
    await refreshSaved({ silent: true });
    showToast('🗑 Removed from Saved');
  } catch (err) {
    showToast(err.message);
  }
}

function openEditModal(id) {
  const item = findItem(id);
  if (!item) return;
  editItemId = id;
  const dlg = document.getElementById('savedEditModal');
  if (!dlg) return;
  document.getElementById('savedEditTitle').value = item.title || '';
  document.getElementById('savedEditNote').value = item.note || '';
  document.getElementById('savedEditTags').value = (item.tags || []).map((t) => `#${t}`).join(', ');
  document.getElementById('savedEditStatus').textContent = '';
  dlg.showModal();
  document.getElementById('savedEditNote')?.focus();
}

async function loadPromoteEntries(bookSlug) {
  const sel = document.getElementById('savedPromoteEntry');
  const status = document.getElementById('savedPromoteStatus');
  const submit = document.getElementById('savedPromoteSubmitBtn');
  if (!sel) return;
  sel.innerHTML = '<option value="">Loading topics…</option>';
  if (submit) submit.disabled = true;
  try {
    const detail = await api(`/api/books/${encodeURIComponent(bookSlug)}`);
    const entries = detail?.entries || [];
    if (!entries.length) {
      sel.innerHTML = '<option value="">No topics yet — create one in the notebook first</option>';
      if (status) status.textContent = 'This book has no topics yet.';
      return;
    }
    sel.innerHTML = entries
      .map((e) => `<option value="${escapeHtml(e.slug)}">${escapeHtml(e.icon || '📓')} ${escapeHtml(e.title)}${e.folder ? ` · ${escapeHtml(e.folder)}` : ''}</option>`)
      .join('');
    if (status) status.textContent = '';
    if (submit) submit.disabled = false;
  } catch (err) {
    sel.innerHTML = '<option value="">Could not load topics</option>';
    if (status) status.textContent = `⚠️ ${err.message}`;
  }
}

async function openPromoteModal(id) {
  const item = findItem(id);
  if (!item) return;
  promoteItemId = id;
  const dlg = document.getElementById('savedPromoteModal');
  if (!dlg) return;
  const label = document.getElementById('savedPromoteItem');
  if (label) label.textContent = `${item.title || 'Saved item'} → choose an authored book & topic`;
  const bookSel = document.getElementById('savedPromoteBook');
  const entrySel = document.getElementById('savedPromoteEntry');
  const status = document.getElementById('savedPromoteStatus');
  const submit = document.getElementById('savedPromoteSubmitBtn');
  if (status) status.textContent = '';
  if (submit) submit.disabled = true;
  if (entrySel) entrySel.innerHTML = '<option value="">Select a book first</option>';
  dlg.showModal();
  try {
    const books = await api('/api/books');
    if (!books?.length) {
      if (bookSel) bookSel.innerHTML = '<option value="">No authored books found</option>';
      if (status) status.textContent = 'Create a personal book first to copy saved items into its topics.';
      return;
    }
    if (bookSel) {
      bookSel.innerHTML = books
        .map((b) => `<option value="${escapeHtml(b.slug)}">${escapeHtml(b.title || b.slug)}</option>`)
        .join('');
      await loadPromoteEntries(books[0].slug);
    }
  } catch (err) {
    if (status) status.textContent = `⚠️ ${err.message}`;
  }
}

export async function toggleSavedFeedItem(subId, item) {
  const key = `feed:${subId}:${item.id}`;
  const payload = {
    kind: item.kind === 'thread' ? 'thread' : 'article',
    source_key: key,
    source_sub_id: subId,
    source_item_id: item.id,
  };
  const res = await api('/api/saved/toggle', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
  await refreshSaved({ silent: true });
  return res;
}

export async function saveFeedQuote(subId, item, quoteText, note = '') {
  const payload = {
    kind: 'quote',
    source_key: `feed:${subId}:${item.id}`,
    source_sub_id: subId,
    source_item_id: item.id,
    quote_text: quoteText,
  };
  if (note && note.trim()) payload.note = note.trim();
  const saved = await api('/api/saved', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
  await refreshSaved({ silent: true });
  return saved;
}

export async function toggleSavedBookPage(payload) {
  const res = await api('/api/saved/toggle', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
  await refreshSaved({ silent: true });
  return res;
}

export async function openSavedItemById(id) {
  if (!id) return;
  callbacks.switchMode?.('saved');
  if (!findItem(id)) {
    await refreshSaved({ silent: true });
  }
  readerItemId = id;
  renderSavedView();
}

export function initSaved(cbs) {
  callbacks = cbs;

  const quickForm = document.getElementById('savedQuickForm');
  quickForm?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const input = document.getElementById('savedQuickInput');
    const tagsInput = document.getElementById('savedQuickTags');
    const text = (input?.value || '').trim();
    if (!text) {
      input?.focus();
      return;
    }
    const btn = quickForm.querySelector('button[type="submit"]');
    if (btn) btn.disabled = true;
    try {
      await api('/api/saved', {
        method: 'POST',
        body: JSON.stringify({
          kind: 'memo',
          summary: text,
          tags: parseTags(tagsInput?.value || ''),
        }),
      });
      if (input) input.value = '';
      if (tagsInput) tagsInput.value = '';
      activeKind = 'all';
      activeTag = '';
      activeSource = '';
      searchQuery = '';
      const search = document.getElementById('savedSearchInput');
      if (search) search.value = '';
      if (state.activeMode !== 'saved') callbacks.switchMode?.('saved');
      await refreshSaved({ silent: true });
      showToast('🔖 Saved to your archive');
    } catch (err) {
      showToast(err.message);
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  document.getElementById('savedSearchInput')?.addEventListener('input', (ev) => {
    searchQuery = ev.currentTarget.value || '';
    renderSavedList();
  });
  document.getElementById('savedSourceFilter')?.addEventListener('change', (ev) => {
    activeSource = ev.currentTarget.value || '';
    renderSavedList();
  });
  document.getElementById('savedKindFilters')?.addEventListener('click', (ev) => {
    const btn = ev.target.closest('[data-skfilter]');
    if (!btn) return;
    activeKind = btn.dataset.skfilter || 'all';
    if (activeKind === 'starred') starredNotesLoaded = false;
    renderSavedList();
  });
  document.getElementById('savedTagFilters')?.addEventListener('click', (ev) => {
    const btn = ev.target.closest('[data-stagfilter]');
    if (!btn) return;
    const tag = btn.dataset.stagfilter || '';
    activeTag = activeTag.toLowerCase() === tag.toLowerCase() ? '' : tag;
    renderSavedList();
  });
  document.getElementById('savedList')?.addEventListener('click', (ev) => {
    const tagBtn = ev.target.closest('.saved-card-tag');
    if (tagBtn) {
      ev.preventDefault();
      const tag = tagBtn.dataset.stagfilter || '';
      activeKind = 'all';
      activeTag = activeTag.toLowerCase() === tag.toLowerCase() ? '' : tag;
      renderSavedList();
      return;
    }
    const btn = ev.target.closest('[data-saved-action]');
    if (!btn) return;
    const action = btn.dataset.savedAction;
    if (action === 'open') {
      openSavedReader(btn.dataset.savedId);
    } else if (action === 'open-page') {
      const item = findItem(btn.dataset.savedId);
      if (item) void callbacks.openSavedBookPage?.(item);
    } else if (action === 'promote') {
      void openPromoteModal(btn.dataset.savedId);
    } else if (action === 'edit') {
      openEditModal(btn.dataset.savedId);
    } else if (action === 'pin') {
      void togglePin(btn.dataset.savedId);
    } else if (action === 'remove') {
      void removeSaved(btn.dataset.savedId);
    } else if (action === 'open-starred') {
      (async () => {
        try {
          await callbacks.loadBook?.(btn.dataset.bookSlug);
          callbacks.jumpToTopic?.(btn.dataset.entrySlug, btn.dataset.messageId);
        } catch (err) {
          showToast(err.message);
        }
      })();
    }
  });

  // Promote dialog
  const promoteDlg = document.getElementById('savedPromoteModal');
  document.getElementById('closeSavedPromoteBtn')?.addEventListener('click', () => promoteDlg?.close());
  document.getElementById('savedPromoteCancelBtn')?.addEventListener('click', () => promoteDlg?.close());
  document.getElementById('savedPromoteBook')?.addEventListener('change', (ev) => {
    if (ev.currentTarget.value) void loadPromoteEntries(ev.currentTarget.value);
  });
  document.getElementById('savedPromoteForm')?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    if (!promoteItemId) return;
    const bookSlug = document.getElementById('savedPromoteBook')?.value || '';
    const entrySlug = document.getElementById('savedPromoteEntry')?.value || '';
    const status = document.getElementById('savedPromoteStatus');
    if (!bookSlug || !entrySlug) {
      if (status) status.textContent = 'Choose a destination book and topic.';
      return;
    }
    const submit = document.getElementById('savedPromoteSubmitBtn');
    if (submit) submit.disabled = true;
    if (status) status.textContent = 'Copying to topic…';
    try {
      const res = await api(`/api/saved/${encodeURIComponent(promoteItemId)}/promote`, {
        method: 'POST',
        body: JSON.stringify({
          book_slug: bookSlug,
          entry_slug: entrySlug,
          include_full_text: Boolean(document.getElementById('savedPromoteIncludeFull')?.checked),
        }),
      });
      promoteDlg?.close();
      showToast(`📤 Copied to "${res.entry_title || entrySlug}" in ${res.book_title || bookSlug}`);
      if (state.book?.meta?.slug === bookSlug) {
        void callbacks.reloadCurrentBook?.({ preserveScroll: true });
      }
    } catch (err) {
      if (status) status.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    } finally {
      if (submit) submit.disabled = false;
    }
  });

  // Edit dialog
  const editDlg = document.getElementById('savedEditModal');
  document.getElementById('closeSavedEditBtn')?.addEventListener('click', () => editDlg?.close());
  document.getElementById('savedEditCancelBtn')?.addEventListener('click', () => editDlg?.close());
  document.getElementById('savedEditForm')?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    if (!editItemId) return;
    const status = document.getElementById('savedEditStatus');
    if (status) status.textContent = 'Saving…';
    try {
      await api(`/api/saved/${encodeURIComponent(editItemId)}`, {
        method: 'PATCH',
        body: JSON.stringify({
          title: document.getElementById('savedEditTitle')?.value || '',
          note: document.getElementById('savedEditNote')?.value || '',
          tags: parseTags(document.getElementById('savedEditTags')?.value || ''),
        }),
      });
      editDlg?.close();
      await refreshSaved({ silent: true });
      if (state.activeMode === 'saved' && readerItemId) renderSavedView();
      showToast('🏷 Saved item updated');
    } catch (err) {
      if (status) status.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    }
  });
}
