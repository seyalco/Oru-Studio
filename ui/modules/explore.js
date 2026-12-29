// Calm Decentralized Discovery:
// - Phase 1: Unified Reading Stream & 6 Transparent On-Device Lenses (w2 = 0)
// - Phase 2: Unified Offline Search across Notebooks, Feeds, .oru Books & Saved
// - Phase 3: Decentralized Static Catalogs (oru-catalog.json) & Author Webring (recommends)
// - Phase 4: Shareable Reading Shelf Packs (.oru-pack.json & OPML)

import { api, escapeHtml, formatRelativeTime, showConfirmDialog, showToast } from './api.js';
import { buildIdentityAvatarHtml, wireAvatarFallbacks } from './palette.js';
import { isKeySaved, toggleSavedFeedItem } from './saved.js';
import { state } from './state.js';

let callbacks = {};
let activeExploreTab = 'stream'; // 'stream' | 'catalogs' | 'search'

const streamState = {
  lens: 'chronological',
  tag: '',
  subId: '',
  q: '',
  unreadOnly: false,
  data: null,
  loading: false,
};

const catalogState = {
  data: null,
  tagFilter: '',
  langFilter: '',
  query: '',
  parsedPack: null,
};

const searchState = {
  q: '',
  scope: 'all',
  data: null,
  seq: 0,
  timer: null,
};

const LENSES = [
  { id: 'chronological', label: '🌊 Chronological', tip: 'Pure newest-first across all followed sites — calm, zero FOMO' },
  { id: 'deep', label: '📖 Deep Reads', tip: 'Long-form articles and offline .oru books only' },
  { id: 'threads', label: '🧵 Short Notes', tip: 'Short chronological updates and threads' },
  { id: 'media', label: '🎧 Media', tip: 'Posts containing images, audio, or video' },
  { id: 'quiet', label: '✨ Quiet Gems', tip: 'Anti-flood fairness: dampens high-frequency feeds so quiet authors shine' },
  { id: 'for_you', label: '🎯 For You (Local)', tip: '100% on-device matching from your 🔖 Saved tags — zero tracking, zero paid ranking (w₂ = 0)' },
];

export function setExploreTab(tab) {
  activeExploreTab = ['stream', 'catalogs', 'search'].includes(tab) ? tab : 'stream';
  document.querySelectorAll('#exploreTopTabs [data-etab]').forEach((btn) => {
    const on = btn.dataset.etab === activeExploreTab;
    btn.classList.toggle('active', on);
    btn.setAttribute('aria-selected', String(on));
  });
  const streamPane = document.getElementById('exploreTabStream');
  const catPane = document.getElementById('exploreTabCatalogs');
  const searchPane = document.getElementById('exploreTabSearch');
  if (streamPane) streamPane.hidden = activeExploreTab !== 'stream';
  if (catPane) catPane.hidden = activeExploreTab !== 'catalogs';
  if (searchPane) searchPane.hidden = activeExploreTab !== 'search';

  if (activeExploreTab === 'stream') void refreshUnifiedStream();
  else if (activeExploreTab === 'catalogs') void refreshExploreDirectory();
  else if (activeExploreTab === 'search') {
    setTimeout(() => document.getElementById('globalSearchInput')?.focus(), 40);
  }
}

export function openExploreTab(tab = 'stream', { query = null } = {}) {
  callbacks.switchMode?.('explore');
  setExploreTab(tab);
  if (tab === 'search' && typeof query === 'string') {
    const inp = document.getElementById('globalSearchInput');
    if (inp) inp.value = query;
    searchState.q = query;
    void runGlobalSearch();
  }
}

// ── PHASE 1: UNIFIED STREAM & TRANSPARENT LENSES ─────────────────────────────

function renderLensBar() {
  const bar = document.getElementById('exploreLensBar');
  if (!bar) return;
  bar.innerHTML = LENSES.map((l) => `
    <button
      type="button"
      class="cat-pill ${streamState.lens === l.id ? 'active' : ''}"
      data-lens="${l.id}"
      title="${escapeHtml(l.tip)}"
    >${l.label}</button>
  `).join('');
  bar.querySelectorAll('[data-lens]').forEach((btn) => {
    btn.addEventListener('click', () => {
      streamState.lens = btn.dataset.lens;
      renderLensBar();
      void refreshUnifiedStream();
    });
  });
}

export async function refreshUnifiedStream() {
  const listEl = document.getElementById('exploreStreamList');
  if (!listEl) return;
  streamState.loading = true;
  if (!streamState.data) {
    listEl.innerHTML = '<div class="sub" style="padding:1rem;">Loading your calm reading stream…</div>';
  }
  const qs = new URLSearchParams();
  qs.set('lens', streamState.lens);
  if (streamState.tag) qs.set('tag', streamState.tag);
  if (streamState.subId) qs.set('sub_id', streamState.subId);
  if (streamState.q.trim()) qs.set('q', streamState.q.trim());
  if (streamState.unreadOnly) qs.set('unread_only', 'true');
  qs.set('limit', '80');

  try {
    streamState.data = await api(`/api/explore/stream?${qs.toString()}`);
    renderUnifiedStream();
  } catch (err) {
    listEl.innerHTML = `<div class="sub" style="color:var(--danger);padding:1rem;">Could not load stream: ${escapeHtml(err.message)}</div>`;
  } finally {
    streamState.loading = false;
  }
}

function renderUnifiedStream() {
  const data = streamState.data;
  const listEl = document.getElementById('exploreStreamList');
  const metaEl = document.getElementById('exploreStreamMeta');
  const bannerEl = document.getElementById('exploreLensTransparency');
  const srcSel = document.getElementById('exploreStreamSourceFilter');
  const tagBar = document.getElementById('exploreStreamTags');
  if (!data || !listEl) return;

  if (metaEl) {
    metaEl.textContent = `${data.total} item${data.total === 1 ? '' : 's'} · ${data.unread_total} unread`;
  }

  // Transparent Lens explanation strip (Pull, never Push; w2 = 0)
  if (bannerEl) {
    if (streamState.lens === 'for_you') {
      bannerEl.hidden = false;
      const tagsHtml = (data.interest_tags || []).length
        ? data.interest_tags.slice(0, 8).map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`).join(' ')
        : '<span class="sub">Save posts with 🔖 and add #tags to teach this local lens what you love.</span>';
      bannerEl.innerHTML = `
        <div style="display:flex;align-items:center;gap:0.45rem;flex-wrap:wrap;">
          <strong>🎯 On-device For You Lens</strong>
          <span class="sub">100% private &amp; offline · zero tracking · zero paid ranking (w₂ = 0)</span>
        </div>
        <div class="feed-tags" style="margin-block-start:0.35rem;">${tagsHtml}</div>
      `;
    } else if (streamState.lens === 'quiet') {
      bannerEl.hidden = false;
      bannerEl.innerHTML = `
        <div><strong>✨ Quiet Gems Lens</strong> <span class="sub">— Logarithmic frequency dampening lifts thoughtful, low-frequency authors so high-volume feeds never drown them out.</span></div>
      `;
    } else {
      bannerEl.hidden = true;
    }
  }

  // Source filter dropdown
  if (srcSel) {
    const prev = streamState.subId;
    srcSel.innerHTML =
      '<option value="">All followed sites</option>' +
      (data.sources || [])
        .map((s) => `<option value="${escapeHtml(s.id)}">${escapeHtml(s.title)} (${s.count})</option>`)
        .join('');
    srcSel.value = prev;
  }

  // Tag filter pills
  if (tagBar) {
    const tags = data.tags || [];
    if (!tags.length) {
      tagBar.innerHTML = '';
    } else {
      tagBar.innerHTML =
        `<button type="button" class="topic-pill ${!streamState.tag ? 'active-tag-pill' : ''}" data-stag="">All tags</button>` +
        tags
          .slice(0, 16)
          .map(
            (t) =>
              `<button type="button" class="topic-pill ${streamState.tag === t ? 'active-tag-pill' : ''}" data-stag="${escapeHtml(t)}">#${escapeHtml(t)}</button>`
          )
          .join('');
      tagBar.querySelectorAll('[data-stag]').forEach((b) => {
        b.addEventListener('click', () => {
          streamState.tag = b.dataset.stag;
          void refreshUnifiedStream();
        });
      });
    }
  }

  const items = data.items || [];
  if (!items.length) {
    const hasSubs = (state.subscriptions || []).length > 0;
    listEl.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:2rem;">${hasSubs ? '🌿' : '🧭'}</div>
        <strong>${hasSubs ? 'Nothing matches this lens yet' : 'Your calm reading sanctuary is ready'}</strong>
        <span class="sub" style="max-inline-size:30rem;">
          ${
            hasSubs
              ? 'Try switching to 🌊 Chronological, clearing tag filters, or syncing your subscriptions.'
              : 'Follow independent websites, .oru books, or browse 🧭 Catalogs & Webring to fill your unified offline stream.'
          }
        </span>
        <div class="row-gap" style="margin-block-start:0.4rem;">
          ${
            hasSubs
              ? '<button type="button" class="ghost-btn compact-btn" id="exploreResetLensBtn">🌊 Show Chronological</button>'
              : '<button type="button" class="primary-btn compact-btn" id="exploreGoCatalogsBtn">🧭 Browse Catalogs</button>'
          }
        </div>
      </div>
    `;
    document.getElementById('exploreResetLensBtn')?.addEventListener('click', () => {
      streamState.lens = 'chronological';
      streamState.tag = '';
      streamState.subId = '';
      streamState.q = '';
      streamState.unreadOnly = false;
      const qInp = document.getElementById('exploreStreamSearch');
      if (qInp) qInp.value = '';
      const uChk = document.getElementById('exploreUnreadOnlyCheck');
      if (uChk) uChk.checked = false;
      renderLensBar();
      void refreshUnifiedStream();
    });
    document.getElementById('exploreGoCatalogsBtn')?.addEventListener('click', () => setExploreTab('catalogs'));
    return;
  }

  listEl.innerHTML = '';
  for (const it of items) {
    const card = document.createElement('article');
    card.className = `explore-stream-card${it.is_unread ? ' is-unread' : ''}`;
    const kindChip =
      it.item_kind === 'book'
        ? '📖 Book'
        : it.item_kind === 'thread'
          ? '🧵 Note'
          : `📝 ${it.reading_minutes} min`;
    const isSaved = isKeySaved(it.uid) || it.is_saved;
    const tagsHtml = (it.tags || [])
      .slice(0, 5)
      .map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`)
      .join('');
    const relTime = it.published_at ? formatRelativeTime(it.published_at) : '';
    const dir = it.dir === 'rtl' ? 'rtl' : 'ltr';

    card.innerHTML = `
      <div class="explore-card-head">
        <div style="display:flex;align-items:center;gap:0.55rem;min-width:0;flex:1;">
          ${buildIdentityAvatarHtml({ title: it.sub_title, faviconUrl: it.sub_favicon_url, siteKind: it.sub_site_kind })}
          <div style="min-width:0;flex:1;">
            <div style="display:flex;align-items:center;gap:0.4rem;flex-wrap:wrap;">
              <strong style="font-size:0.84rem;" dir="auto">${escapeHtml(it.sub_title)}</strong>
              <span class="edition-chip">${kindChip}</span>
              ${it.has_media ? '<span class="edition-chip" title="Includes media">🖼️ Media</span>' : ''}
              ${it.is_unread ? '<span class="unread-badge" title="Unread">New</span>' : ''}
              ${relTime ? `<span class="sub">· ${escapeHtml(relTime)}</span>` : ''}
            </div>
            ${it.match_reason ? `<div class="explore-reason-pill">${escapeHtml(it.match_reason)}</div>` : ''}
          </div>
        </div>
        ${
          it.item_kind !== 'book'
            ? `<button type="button" class="ghost-btn compact-btn es-save-btn ${isSaved ? 'is-saved active-pill' : ''}" aria-pressed="${isSaved ? 'true' : 'false'}" title="${isSaved ? 'Saved in 🔖 Saved' : 'Save to 🔖 Saved'}">${isSaved ? '🔖 Saved' : '🔖'}</button>`
            : ''
        }
      </div>

      <button type="button" class="explore-card-title es-open-btn" dir="${dir}">${escapeHtml(it.title)}</button>
      ${it.summary ? `<p class="explore-card-summary" dir="${dir}">${escapeHtml(it.summary.slice(0, 260))}</p>` : ''}
      ${tagsHtml ? `<div class="feed-tags">${tagsHtml}</div>` : ''}

      <div class="explore-card-foot">
        <div class="row-gap" style="flex-wrap:wrap;">
          <button type="button" class="primary-btn compact-btn es-open-btn">${it.item_kind === 'book' ? '📖 Open Book' : '📖 Read Offline'}</button>
          ${it.original_url ? `<a class="ghost-btn compact-btn" href="${escapeHtml(it.original_url)}" target="_blank" rel="noopener noreferrer">🌐 Original</a>` : ''}
        </div>
      </div>
    `;

    wireAvatarFallbacks(card);
    card.querySelectorAll('.es-open-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        if (it.item_kind === 'book') {
          callbacks.openReceivedBookInViewer?.(it.sub_id, 'book');
        } else {
          callbacks.openReceivedBookInViewer?.(it.sub_id, 'feed', { articleId: it.item_id });
        }
      });
    });
    card.querySelector('.es-save-btn')?.addEventListener('click', async (ev) => {
      const btn = ev.currentTarget;
      btn.disabled = true;
      try {
        const res = await toggleSavedFeedItem(it.sub_id, {
          id: it.item_id,
          title: it.title,
          summary: it.summary,
          link: it.original_url || '',
          published_at: it.published_at,
          kind: it.item_kind === 'thread' ? 'thread' : 'post',
          tags: it.tags || [],
        });
        btn.classList.toggle('is-saved', Boolean(res.saved));
        btn.classList.toggle('active-pill', Boolean(res.saved));
        btn.setAttribute('aria-pressed', res.saved ? 'true' : 'false');
        btn.textContent = res.saved ? '🔖 Saved' : '🔖';
        showToast(res.saved ? `🔖 Saved "${it.title}"` : 'Removed from Saved');
      } catch (err) {
        showToast(`Save failed: ${err.message}`);
      } finally {
        btn.disabled = false;
      }
    });

    listEl.appendChild(card);
  }
}

// ── PHASE 3 & 4: DECENTRALIZED CATALOGS, WEBRING & PACKS ─────────────────────

export async function refreshExploreDirectory() {
  const host = document.getElementById('exploreCatalogsList');
  const webringBox = document.getElementById('exploreWebringSection');
  if (!host) return;
  try {
    catalogState.data = await api('/api/explore/directory');
    renderExploreDirectory();
  } catch (err) {
    host.innerHTML = `<div class="sub" style="color:var(--danger);">Could not load catalogs: ${escapeHtml(err.message)}</div>`;
    if (webringBox) webringBox.hidden = true;
  }
}

async function subscribeFromExplore(url, title, btnEl) {
  if (btnEl) {
    btnEl.disabled = true;
    btnEl.textContent = '⏳ Subscribing…';
  }
  try {
    const sub = await api('/api/subscriptions', {
      method: 'POST',
      body: JSON.stringify({ source: url, auto_update: true, receive_now: true }),
    });
    await callbacks.refreshSubscriptions?.({ silent: true });
    await refreshExploreDirectory();
    showToast(`✅ Subscribed & downloaded "${sub.title || title}"`);
  } catch (err) {
    showToast(`Subscribe failed: ${err.message}`);
    if (btnEl) {
      btnEl.disabled = false;
      btnEl.textContent = '⬇ Subscribe';
    }
  }
}

function renderExploreDirectory() {
  const data = catalogState.data;
  const host = document.getElementById('exploreCatalogsList');
  const webringSec = document.getElementById('exploreWebringSection');
  const webringList = document.getElementById('exploreWebringList');
  if (!data || !host) return;

  // 1. Author Webring ("Recommended by sites you follow")
  const webring = data.webring || [];
  if (webringSec && webringList) {
    if (!webring.length) {
      webringSec.hidden = true;
    } else {
      webringSec.hidden = false;
      webringList.innerHTML = '';
      for (const rec of webring) {
        const card = document.createElement('div');
        card.className = 'catalog-entry-card';
        const tagsHtml = (rec.tags || [])
          .slice(0, 5)
          .map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`)
          .join('');
        card.innerHTML = `
          <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:0.6rem;flex-wrap:wrap;">
            <div style="min-width:0;flex:1;">
              <div class="sub-title-row">
                <strong dir="auto">${escapeHtml(rec.title)}</strong>
                ${rec.language ? `<span class="lang-chip">${escapeHtml(rec.language.toUpperCase())}</span>` : ''}
                <span class="static-site-pill">🤝 Recommended by ${escapeHtml(rec.recommended_by.join(', '))}</span>
              </div>
              ${rec.description ? `<p class="explore-card-summary" dir="auto">${escapeHtml(rec.description)}</p>` : ''}
              <div class="sub-card-source" dir="ltr">${escapeHtml(rec.url)}</div>
              ${tagsHtml ? `<div class="feed-tags" style="margin-block-start:0.3rem;">${tagsHtml}</div>` : ''}
            </div>
            <div>
              ${
                rec.already_subscribed
                  ? '<span class="status-chip status-synced"><i class="status-dot"></i>Subscribed</span>'
                  : '<button type="button" class="primary-btn compact-btn wr-sub-btn">⬇ Subscribe</button>'
              }
            </div>
          </div>
        `;
        card.querySelector('.wr-sub-btn')?.addEventListener('click', (ev) => {
          void subscribeFromExplore(rec.url, rec.title, ev.currentTarget);
        });
        webringList.appendChild(card);
      }
    }
  }

  // 2. Curated Catalogs
  const catalogs = data.catalogs || [];
  const q = catalogState.query.trim().toLowerCase();
  const langF = catalogState.langFilter.trim().toLowerCase();
  host.innerHTML = '';

  if (!catalogs.length) {
    host.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:2rem;">🧭</div>
        <strong>No catalogs added yet</strong>
        <span class="sub">Paste any static <code>oru-catalog.json</code> URL above to explore independent writers and .oru books.</span>
      </div>
    `;
    return;
  }

  for (const cat of catalogs) {
    const entries = (cat.entries || []).filter((e) => {
      if (langF && !(e.language || '').toLowerCase().startsWith(langF)) return false;
      if (!q) return true;
      const hay = `${e.title || ''} ${e.author || ''} ${e.description || ''} ${(e.tags || []).join(' ')} ${e.featured_note || ''}`.toLowerCase();
      return hay.includes(q);
    });

    const sec = document.createElement('div');
    sec.className = 'card stack catalog-shelf-card';
    sec.innerHTML = `
      <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:0.6rem;flex-wrap:wrap;">
        <div style="min-width:0;flex:1;">
          <div class="sub-title-row">
            <span style="font-size:1.15rem;">${escapeHtml(cat.icon || '🧭')}</span>
            <strong dir="auto">${escapeHtml(cat.title)}</strong>
            <span class="edition-chip">${entries.length} site${entries.length === 1 ? '' : 's'}</span>
            ${cat.curator?.name ? `<span class="sub">Curated by ${escapeHtml(cat.curator.name)}</span>` : ''}
          </div>
          ${cat.description ? `<div class="sub" dir="auto" style="margin-block-start:0.2rem;">${escapeHtml(cat.description)}</div>` : ''}
          ${cat.last_error ? `<div class="sub" style="color:var(--danger);">⚠️ ${escapeHtml(cat.last_error)}</div>` : ''}
        </div>
        <div class="row-gap">
          ${cat.source_kind !== 'builtin' ? '<button type="button" class="ghost-btn compact-btn cat-refresh-btn" title="Refresh catalog">🔄</button>' : ''}
          <button type="button" class="tiny-btn danger cat-remove-btn" title="Remove catalog">🗑</button>
        </div>
      </div>
      <div class="catalog-entries-grid"></div>
    `;

    const grid = sec.querySelector('.catalog-entries-grid');
    if (!entries.length) {
      grid.innerHTML = '<div class="sub">No matching sites in this catalog.</div>';
    } else {
      for (const e of entries) {
        const card = document.createElement('article');
        card.className = 'catalog-entry-card';
        const kindBadge =
          e.kind === 'static_zip'
            ? '<span class="static-site-pill">📦 Static Site</span>'
            : e.kind === 'rss_site'
              ? '<span class="rss-site-pill">📰 RSS Site</span>'
              : '<span class="sub-badge">📖 Oru Edition</span>';
        const tagsHtml = (e.tags || [])
          .slice(0, 6)
          .map((t) => `<span class="topic-pill">#${escapeHtml(t)}</span>`)
          .join('');
        card.innerHTML = `
          <div style="display:flex;align-items:flex-start;gap:0.65rem;">
            ${buildIdentityAvatarHtml({ title: e.title, faviconUrl: e.favicon_url, siteKind: e.kind || 'oru' })}
            <div style="min-width:0;flex:1;">
              <div class="sub-title-row">
                <strong dir="auto">${escapeHtml(e.title)}</strong>
                ${kindBadge}
                ${e.language ? `<span class="lang-chip">${escapeHtml(e.language.toUpperCase())}${e.dir ? ` · ${escapeHtml(e.dir.toUpperCase())}` : ''}</span>` : ''}
              </div>
              ${e.author ? `<div class="sub">By ${escapeHtml(e.author)}</div>` : ''}
            </div>
          </div>
          ${e.description ? `<p class="explore-card-summary" dir="auto">${escapeHtml(e.description)}</p>` : ''}
          ${e.featured_note ? `<div class="explore-reason-pill" dir="auto">💬 ${escapeHtml(e.featured_note)}</div>` : ''}
          ${tagsHtml ? `<div class="feed-tags">${tagsHtml}</div>` : ''}
          <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;flex-wrap:wrap;margin-block-start:auto;padding-block-start:0.35rem;">
            <a class="ghost-btn compact-btn" href="${escapeHtml(e.url)}" target="_blank" rel="noopener noreferrer">🌐 Visit</a>
            ${
              e.already_subscribed
                ? '<span class="status-chip status-synced"><i class="status-dot"></i>Subscribed</span>'
                : '<button type="button" class="primary-btn compact-btn ce-sub-btn">⬇ Subscribe</button>'
            }
          </div>
        `;
        wireAvatarFallbacks(card);
        card.querySelector('.ce-sub-btn')?.addEventListener('click', (ev) => {
          void subscribeFromExplore(e.url, e.title, ev.currentTarget);
        });
        grid.appendChild(card);
      }
    }

    sec.querySelector('.cat-refresh-btn')?.addEventListener('click', async (ev) => {
      const btn = ev.currentTarget;
      btn.disabled = true;
      try {
        await api(`/api/explore/catalogs/${encodeURIComponent(cat.id)}/refresh`, { method: 'POST' });
        await refreshExploreDirectory();
        showToast(`Refreshed "${cat.title}"`);
      } catch (err) {
        showToast(`Refresh failed: ${err.message}`);
      } finally {
        btn.disabled = false;
      }
    });
    sec.querySelector('.cat-remove-btn')?.addEventListener('click', async () => {
      const ok = await showConfirmDialog(
        'Remove Catalog?',
        `Remove "${cat.title}" from Explore? Your existing subscriptions stay untouched.`,
        'Remove',
        true
      );
      if (!ok) return;
      await api(`/api/explore/catalogs/${encodeURIComponent(cat.id)}`, { method: 'DELETE' });
      await refreshExploreDirectory();
      showToast(`Removed catalog "${cat.title}"`);
    });

    host.appendChild(sec);
  }
}

// ── PHASE 4: IMPORT / EXPORT PACKS MODAL ─────────────────────────────────────

function openPackImportModal() {
  const dlg = document.getElementById('packImportModal');
  if (!dlg) return;
  catalogState.parsedPack = null;
  const ta = document.getElementById('packImportTextarea');
  if (ta) ta.value = '';
  const prev = document.getElementById('packImportPreview');
  if (prev) {
    prev.hidden = true;
    prev.innerHTML = '';
  }
  const st = document.getElementById('packImportStatus');
  if (st) st.textContent = '';
  const subBtn = document.getElementById('packSubscribeSelectedBtn');
  if (subBtn) subBtn.hidden = true;
  dlg.showModal();
  ta?.focus();
}

async function parsePackText(raw) {
  const prev = document.getElementById('packImportPreview');
  const st = document.getElementById('packImportStatus');
  const subBtn = document.getElementById('packSubscribeSelectedBtn');
  if (!raw.trim()) {
    if (st) st.textContent = 'Paste or choose an oru-catalog.json / .opml file first.';
    return;
  }
  if (st) st.textContent = 'Parsing shelf…';
  try {
    const parsed = await api('/api/explore/packs/parse', {
      method: 'POST',
      body: JSON.stringify({ content: raw }),
    });
    catalogState.parsedPack = parsed;
    if (st) st.textContent = `✓ Found ${parsed.entries.length} site(s) in "${parsed.title}" (${parsed.format.toUpperCase()})`;
    if (prev) {
      prev.hidden = false;
      prev.innerHTML = parsed.entries
        .map(
          (e, idx) => `
          <label class="check-row" style="padding:0.35rem 0.45rem;border-radius:0.45rem;background:var(--surface-2);">
            <input type="checkbox" class="pack-entry-chk" data-idx="${idx}" ${e.already_subscribed ? '' : 'checked'} />
            <span style="min-width:0;flex:1;">
              <strong dir="auto">${escapeHtml(e.title)}</strong>
              ${e.already_subscribed ? '<span class="sub"> · already subscribed</span>' : ''}
              <div class="sub-card-source" dir="ltr">${escapeHtml(e.url)}</div>
            </span>
          </label>
        `
        )
        .join('');
    }
    if (subBtn) subBtn.hidden = !parsed.entries.length;
  } catch (err) {
    catalogState.parsedPack = null;
    if (prev) prev.hidden = true;
    if (subBtn) subBtn.hidden = true;
    if (st) st.textContent = `⚠️ ${err.message}`;
  }
}

// ── PHASE 2: UNIFIED OFFLINE SEARCH ──────────────────────────────────────────

async function runGlobalSearch() {
  const host = document.getElementById('globalSearchResults');
  const countsEl = document.getElementById('globalSearchCounts');
  if (!host) return;
  const q = searchState.q.trim();
  if (!q) {
    host.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:2rem;">🔎</div>
        <strong>Search your entire offline universe</strong>
        <span class="sub">Instantly searches authored Notebooks, cached Feeds, installed .oru Books (including <code>search-index.json</code>), and your 🔖 Saved archive — 100% offline.</span>
      </div>
    `;
    if (countsEl) countsEl.textContent = '';
    return;
  }
  const seq = ++searchState.seq;
  const qs = new URLSearchParams({ q, scope: searchState.scope, limit: '60' });
  try {
    const res = await api(`/api/search/global?${qs.toString()}`);
    if (seq !== searchState.seq) return;
    searchState.data = res;
    renderGlobalSearchResults(res);
  } catch (err) {
    if (seq !== searchState.seq) return;
    host.innerHTML = `<div class="sub" style="color:var(--danger);">Search failed: ${escapeHtml(err.message)}</div>`;
  }
}

function renderGlobalSearchResults(res) {
  const host = document.getElementById('globalSearchResults');
  const countsEl = document.getElementById('globalSearchCounts');
  if (!host) return;
  if (countsEl) {
    const c = res.counts || {};
    countsEl.textContent = `${res.total} match${res.total === 1 ? '' : 'es'} · 💬 ${c.notebooks || 0} Notebooks · 📰 ${c.feeds || 0} Feeds · 📖 ${c.books || 0} Books · 🔖 ${c.saved || 0} Saved`;
  }
  const list = res.results || [];
  if (!list.length) {
    host.innerHTML = `
      <div class="feed-empty-state">
        <div style="font-size:1.8rem;">📭</div>
        <strong>No matches for "${escapeHtml(res.query)}"</strong>
        <span class="sub">Try a shorter word or switch scope to All.</span>
      </div>
    `;
    return;
  }
  host.innerHTML = '';
  for (const hit of list) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'insp-item global-search-hit';
    const badgeLabel =
      hit.scope === 'notebook'
        ? '💬 Notebook'
        : hit.scope === 'feed'
          ? '📰 Feed'
          : hit.scope === 'book'
            ? '📖 .oru Book'
            : '🔖 Saved';
    const dir = hit.dir === 'rtl' ? 'rtl' : 'ltr';
    btn.innerHTML = `
      <div style="display:flex;justify-content:space-between;align-items:center;gap:0.5rem;flex-wrap:wrap;">
        <strong dir="${dir}">${escapeHtml(hit.icon || '📄')} ${escapeHtml(hit.title)}</strong>
        <span class="edition-chip">${badgeLabel}</span>
      </div>
      <div class="sub" dir="auto">${escapeHtml(hit.subtitle)}</div>
      ${hit.snippet ? `<div dir="${dir}" style="color:var(--fg-soft);font-size:0.82rem;line-height:1.5;">${escapeHtml(hit.snippet)}</div>` : ''}
    `;
    btn.addEventListener('click', () => void openGlobalSearchHit(hit));
    host.appendChild(btn);
  }
}

export async function openGlobalSearchHit(hit) {
  if (!hit) return;
  if (hit.scope === 'notebook' && hit.book_slug && hit.entry_slug) {
    if (state.book?.meta?.slug !== hit.book_slug) {
      await callbacks.loadBook?.(hit.book_slug);
    }
    await callbacks.jumpToTopic?.(hit.entry_slug, hit.message_id || null);
  } else if (hit.scope === 'feed' && hit.sub_id) {
    await callbacks.openReceivedBookInViewer?.(hit.sub_id, 'feed', { articleId: hit.item_id });
  } else if (hit.scope === 'book' && hit.sub_id) {
    await callbacks.openReceivedBookInViewer?.(hit.sub_id, 'book', { archivePath: hit.archive_path });
  } else if (hit.scope === 'saved' && hit.saved_id) {
    await callbacks.openSavedItemById?.(hit.saved_id);
  }
}

// ── INIT ─────────────────────────────────────────────────────────────────────

export function initExplore(cbs) {
  callbacks = cbs;
  renderLensBar();

  document.querySelectorAll('#exploreTopTabs [data-etab]').forEach((btn) => {
    btn.addEventListener('click', () => setExploreTab(btn.dataset.etab));
  });

  // Stream controls
  document.getElementById('exploreStreamRefreshBtn')?.addEventListener('click', () => void refreshUnifiedStream());
  document.getElementById('exploreStreamSourceFilter')?.addEventListener('change', (ev) => {
    streamState.subId = ev.currentTarget.value;
    void refreshUnifiedStream();
  });
  document.getElementById('exploreUnreadOnlyCheck')?.addEventListener('change', (ev) => {
    streamState.unreadOnly = Boolean(ev.currentTarget.checked);
    void refreshUnifiedStream();
  });
  let streamSearchTimer = null;
  document.getElementById('exploreStreamSearch')?.addEventListener('input', (ev) => {
    streamState.q = ev.currentTarget.value || '';
    if (streamSearchTimer) clearTimeout(streamSearchTimer);
    streamSearchTimer = setTimeout(() => void refreshUnifiedStream(), 200);
  });

  // Catalogs controls
  document.getElementById('addCatalogForm')?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const inp = document.getElementById('catalogSourceInput');
    const st = document.getElementById('catalogFormStatus');
    const source = (inp?.value || '').trim();
    if (!source) return;
    if (st) st.textContent = 'Adding catalog…';
    try {
      const added = await api('/api/explore/catalogs', {
        method: 'POST',
        body: JSON.stringify({ source }),
      });
      if (inp) inp.value = '';
      if (st) st.textContent = `✅ Added "${added.catalog?.title || 'Catalog'}"`;
      await refreshExploreDirectory();
      showToast(`✅ Added catalog "${added.catalog?.title || 'Catalog'}"`);
    } catch (err) {
      if (st) st.textContent = `⚠️ ${err.message}`;
      showToast(err.message);
    }
  });
  document.getElementById('catalogFilterInput')?.addEventListener('input', (ev) => {
    catalogState.query = ev.currentTarget.value || '';
    renderExploreDirectory();
  });
  document.getElementById('catalogLangFilter')?.addEventListener('change', (ev) => {
    catalogState.langFilter = ev.currentTarget.value || '';
    renderExploreDirectory();
  });

  // Pack Import/Export
  document.getElementById('openPackImportBtn')?.addEventListener('click', openPackImportModal);
  document.getElementById('closePackImportBtn')?.addEventListener('click', () => {
    document.getElementById('packImportModal')?.close();
  });
  document.getElementById('packImportFileInput')?.addEventListener('change', async (ev) => {
    const file = ev.currentTarget.files?.[0];
    ev.currentTarget.value = '';
    if (!file) return;
    const text = await file.text();
    const ta = document.getElementById('packImportTextarea');
    if (ta) ta.value = text;
    await parsePackText(text);
  });
  document.getElementById('packParseBtn')?.addEventListener('click', () => {
    void parsePackText(document.getElementById('packImportTextarea')?.value || '');
  });
  document.getElementById('packSubscribeSelectedBtn')?.addEventListener('click', async (ev) => {
    const parsed = catalogState.parsedPack;
    if (!parsed) return;
    const checks = Array.from(document.querySelectorAll('#packImportPreview .pack-entry-chk:checked'));
    if (!checks.length) {
      showToast('Select at least one site to subscribe.');
      return;
    }
    const btn = ev.currentTarget;
    const st = document.getElementById('packImportStatus');
    btn.disabled = true;
    let okCount = 0;
    for (let i = 0; i < checks.length; i++) {
      const entry = parsed.entries[Number(checks[i].dataset.idx)];
      if (!entry) continue;
      if (st) st.textContent = `Subscribing ${i + 1}/${checks.length}: ${entry.title}…`;
      try {
        await api('/api/subscriptions', {
          method: 'POST',
          body: JSON.stringify({ source: entry.url, auto_update: true, receive_now: false }),
        });
        okCount += 1;
      } catch {}
    }
    btn.disabled = false;
    document.getElementById('packImportModal')?.close();
    await callbacks.refreshSubscriptions?.({ silent: true });
    await refreshExploreDirectory();
    showToast(`✅ Added ${okCount} subscription${okCount === 1 ? '' : 's'} from pack`);
  });

  // Global search controls
  document.getElementById('globalSearchInput')?.addEventListener('input', (ev) => {
    searchState.q = ev.currentTarget.value || '';
    if (searchState.timer) clearTimeout(searchState.timer);
    searchState.timer = setTimeout(() => void runGlobalSearch(), 180);
  });
  document.querySelectorAll('#globalSearchScopeBar [data-gscope]').forEach((btn) => {
    btn.addEventListener('click', () => {
      searchState.scope = btn.dataset.gscope;
      document.querySelectorAll('#globalSearchScopeBar [data-gscope]').forEach((b) => {
        b.classList.toggle('active', b === btn);
      });
      void runGlobalSearch();
    });
  });
}
