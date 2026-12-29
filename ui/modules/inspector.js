// Right-side Topic Inspector Drawer (Telegram Contact/Channel Info + Obsidian Backlinks).

import {
  api,
  buildMediaContextActions,
  escapeHtml,
  formatRelativeTime,
  openLightbox,
  shareMediaFile,
} from './api.js';
import { getActiveEntry, state } from './state.js';

let callbacks = {};

export function initInspector(cbs) {
  callbacks = cbs;

  document.getElementById('toggleInspectorBtn').addEventListener('click', () => {
    setInspectorOpen(!state.inspectorOpen);
  });
  document.getElementById('closeInspectorBtn').addEventListener('click', () => {
    setInspectorOpen(false);
  });

  document.querySelectorAll('#inspectorTabs .insp-tab').forEach((tab) => {
    tab.addEventListener('click', () => {
      state.inspectorTab = tab.dataset.inspTab;
      document.querySelectorAll('#inspectorTabs .insp-tab').forEach((t) =>
        t.classList.toggle('active', t === tab)
      );
      renderInspector();
    });
  });
}

export function setInspectorOpen(open) {
  state.inspectorOpen = Boolean(open);
  localStorage.setItem('oru-studio-inspector', state.inspectorOpen ? '1' : '0');
  const pane = document.getElementById('inspectorPane');
  const btn = document.getElementById('toggleInspectorBtn');
  const show = state.inspectorOpen && state.editMode !== 'textmaker';
  pane.hidden = !show;
  btn.classList.toggle('active-pill', show);
  if (show) renderInspector();
}

function collectAttachments(entry) {
  const out = [];
  for (const m of entry.messages || []) {
    if (m.media_url) {
      out.push({
        msg: m,
        kind: m.kind,
        url: m.media_url,
        name: m.media_name || m.media_url.replace(/^media\//, ''),
      });
    }
    for (const a of m.attachments || []) {
      out.push({
        msg: m,
        kind: a.kind,
        url: a.media_url,
        name: a.media_name || a.media_url.replace(/^media\//, ''),
      });
    }
  }
  return out;
}

export async function renderInspector() {
  const pane = document.getElementById('inspectorPane');
  if (pane.hidden) return;
  const body = document.getElementById('inspectorBody');
  const entry = getActiveEntry();
  if (!entry || !state.book) {
    body.innerHTML = '<div class="muted">Select a topic to inspect.</div>';
    return;
  }

  const bookSlug = state.book.meta.slug;
  const tab = state.inspectorTab;
  let assetEntry = entry;
  if (
    (tab === 'voice' || tab === 'media' || tab === 'files') &&
    (entry.total_count || 0) > (entry.messages || []).length
  ) {
    try {
      const page = await api(
        `/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages?assets_only=true&limit=300`
      );
      if (state.entrySlug !== entry.slug || state.inspectorTab !== tab) return;
      assetEntry = { ...entry, messages: page.messages || entry.messages || [] };
    } catch {}
  }

  const allAtts = collectAttachments(assetEntry);
  body.innerHTML = '';

  if (tab === 'overview') {
    const pinned = entry.pinned_messages?.length
      ? entry.pinned_messages
      : (entry.messages || []).filter((m) => m.pinned);
    const starred = (entry.messages || []).filter((m) => m.starred);
    const headings = [];
    for (const m of entry.messages || []) {
      for (const line of (m.body || '').split('\n')) {
        const match = line.match(/^(#{1,3})\s+(.+)/);
        if (match) headings.push({ level: match[1].length, text: match[2].trim(), msgId: m.id });
      }
    }

    const totalNotes = typeof entry.total_count === 'number' ? entry.total_count : (entry.messages?.length || 0);
    const stats = document.createElement('div');
    stats.className = 'row-2';
    stats.innerHTML = `
      <div class="insp-item" style="cursor:default;"><strong>${totalNotes}</strong><span class="sub">Total Notes</span></div>
      <div class="insp-item" style="cursor:default;"><strong>${allAtts.length}</strong><span class="sub">Media &amp; Voice</span></div>
    `;
    body.appendChild(stats);

    // Parent & Child Topic Hierarchy section
    const allTopics = state.book.entries || [];
    const parentTopic = entry.parent_slug ? allTopics.find((t) => t.slug === entry.parent_slug) : null;
    const childTopics = allTopics.filter((t) => t.parent_slug === entry.slug);

    if (parentTopic) {
      const ph = document.createElement('div');
      ph.className = 'sub';
      ph.style.fontWeight = '700';
      ph.textContent = '⬆️ Parent Topic';
      body.appendChild(ph);

      const pb = document.createElement('button');
      pb.type = 'button';
      pb.className = 'insp-item';
      pb.innerHTML = `<strong>${escapeHtml(parentTopic.icon || '📓')} ${escapeHtml(parentTopic.title)}</strong><span class="sub">${parentTopic.folder || 'Top-level'} · ${parentTopic.message_count ?? 0} notes</span>`;
      pb.addEventListener('click', () => callbacks.jumpToTopic(parentTopic.slug));
      body.appendChild(pb);
    }

    const chHead = document.createElement('div');
    chHead.style.cssText = 'display:flex;align-items:center;justify-content:space-between;gap:0.4rem;';
    chHead.innerHTML = `<span class="sub" style="font-weight:700;">↳ Child Topics (${childTopics.length})</span>`;
    const addSubBtn = document.createElement('button');
    addSubBtn.type = 'button';
    addSubBtn.className = 'tiny-btn';
    addSubBtn.textContent = '+ Add Child';
    addSubBtn.addEventListener('click', () =>
      callbacks.openTopicModal(null, {
        defaultParentSlug: entry.slug,
        defaultFolder: entry.folder || '',
        defaultLocale: entry.locale || state.book?.meta?.default_locale || 'en',
      })
    );
    chHead.appendChild(addSubBtn);
    body.appendChild(chHead);

    if (childTopics.length) {
      for (const child of childTopics) {
        const cb = document.createElement('button');
        cb.type = 'button';
        cb.className = 'insp-item';
        cb.innerHTML = `<strong>${escapeHtml(child.icon || '📓')} ${escapeHtml(child.title)}</strong><span class="sub">${child.message_count ?? 0} notes · ${formatRelativeTime(child.updated_at)}</span>`;
        cb.addEventListener('click', () => callbacks.jumpToTopic(child.slug));
        body.appendChild(cb);
      }
    }

    if (pinned.length) {
      const h = document.createElement('div');
      h.className = 'sub';
      h.style.fontWeight = '700';
      h.textContent = `📌 Pinned (${pinned.length})`;
      body.appendChild(h);
      for (const m of pinned) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'insp-item';
        b.innerHTML = `<strong>${escapeHtml((m.body || m.media_name || 'Pinned note').slice(0, 80))}</strong><span class="sub">${formatRelativeTime(m.created_at)}</span>`;
        b.addEventListener('click', () => callbacks.scrollToMessage(m.id));
        body.appendChild(b);
      }
    }

    if (starred.length) {
      const h = document.createElement('div');
      h.className = 'sub';
      h.style.fontWeight = '700';
      h.textContent = `⭐ Starred (${starred.length})`;
      body.appendChild(h);
      for (const m of starred) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'insp-item';
        b.innerHTML = `<strong>${escapeHtml((m.body || m.media_name || 'Starred note').slice(0, 80))}</strong><span class="sub">${formatRelativeTime(m.created_at)}</span>`;
        b.addEventListener('click', () => callbacks.scrollToMessage(m.id));
        body.appendChild(b);
      }
    }

    if (headings.length) {
      const h = document.createElement('div');
      h.className = 'sub';
      h.style.fontWeight = '700';
      h.textContent = `Outline (${headings.length})`;
      body.appendChild(h);
      for (const hd of headings) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'insp-item';
        b.style.paddingInlineStart = `${0.55 + (hd.level - 1) * 0.55}rem`;
        b.textContent = hd.text;
        b.addEventListener('click', () => callbacks.scrollToMessage(hd.msgId));
        body.appendChild(b);
      }
    }

    if (!pinned.length && !starred.length && !headings.length) {
      const p = document.createElement('div');
      p.className = 'muted';
      p.textContent = 'Pin or star important notes, or add # headings, to build an instant topic outline here.';
      body.appendChild(p);
    }
    return;
  }

  if (tab === 'voice') {
    const voices = allAtts.filter(
      (a) => a.kind === 'voice' || /\.(opus|mp3|m4a|ogg|oga|wav|flac|aac)$/i.test(a.url)
    );
    if (!voices.length) {
      body.innerHTML = '<div class="muted">No voice memos recorded in this topic yet.</div>';
      return;
    }
    const renderVoices = (limit) => {
      body.innerHTML = '';
      voices.slice(0, limit).forEach((v, idx) => {
        const filename = v.url.replace(/^media\//, '');
        const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
        const card = document.createElement('div');
        card.className = 'insp-item';
        card.style.cursor = 'default';
        card.innerHTML = `
          <div style="display:flex;justify-content:space-between;align-items:center;gap:0.35rem;">
            <strong style="min-width:0;overflow:hidden;text-overflow:ellipsis;">🎙️ ${escapeHtml(v.name)}</strong>
            <div class="row-gap" style="gap:0.25rem;">
              <button type="button" class="tiny-btn insp-share-btn" title="Share to TTS / External App">📤</button>
              <button type="button" class="tiny-btn insp-jump-btn">Jump</button>
            </div>
          </div>
          ${v.msg.body ? `<span class="sub">${escapeHtml(v.msg.body.slice(0, 95))}</span>` : ''}
          <audio controls preload="none" src="${src}" style="width:100%;height:32px;margin-top:0.25rem;"></audio>
        `;
        card.querySelector('.insp-jump-btn').addEventListener('click', () => callbacks.scrollToMessage(v.msg.id));
        card.querySelector('.insp-share-btn').addEventListener('click', () => void shareMediaFile(bookSlug, filename, v.name));
        card.addEventListener('contextmenu', (ev) => {
          ev.preventDefault();
          callbacks.showContextMenu?.(ev.clientX, ev.clientY, buildMediaContextActions(bookSlug, filename, v.name));
        });
        const audio = card.querySelector('audio');
        audio.addEventListener('ended', () => {
          const nextAudio = body.querySelectorAll('audio')[idx + 1];
          if (nextAudio) nextAudio.play().catch(() => {});
        });
        body.appendChild(card);
      });
      if (voices.length > limit) {
        const more = document.createElement('button');
        more.type = 'button';
        more.className = 'ghost-btn compact-btn';
        more.textContent = `Show more (${voices.length - limit} remaining)`;
        more.addEventListener('click', () => renderVoices(limit + 50));
        body.appendChild(more);
      }
    };
    renderVoices(50);
    return;
  }

  if (tab === 'media') {
    const imgs = allAtts.filter(
      (a) => a.kind === 'image' || /\.(png|jpe?g|webp|gif|svg|avif)$/i.test(a.url)
    );
    const vids = allAtts.filter(
      (a) => a.kind === 'video' || /\.(mp4|mov|webm|mkv)$/i.test(a.url)
    );
    if (!imgs.length && !vids.length) {
      body.innerHTML = '<div class="muted">No photos or videos in this topic yet.</div>';
      return;
    }
    if (imgs.length) {
      const grid = document.createElement('div');
      grid.className = 'insp-media-grid';
      for (const im of imgs.slice(0, 80)) {
        const filename = im.url.replace(/^media\//, '');
        const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
        const tile = document.createElement('div');
        tile.className = 'insp-media-tile';
        const thumbSrc = /\.svg$/i.test(filename) ? src : `${src}?thumb=1&w=320`;
        tile.innerHTML = `<img src="${thumbSrc}" alt="${escapeHtml(im.name)}" loading="lazy" decoding="async" />`;
        tile.addEventListener('click', () => openLightbox(src));
        tile.addEventListener('contextmenu', (ev) => {
          ev.preventDefault();
          callbacks.showContextMenu?.(ev.clientX, ev.clientY, buildMediaContextActions(bookSlug, filename, im.name));
        });
        grid.appendChild(tile);
      }
      body.appendChild(grid);
    }
    for (const v of vids.slice(0, 30)) {
      const filename = v.url.replace(/^media\//, '');
      const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
      const card = document.createElement('div');
      card.className = 'insp-item';
      card.innerHTML = `<strong>🎬 ${escapeHtml(v.name)}</strong><video controls preload="none" playsinline src="${src}" style="width:100%;border-radius:0.45rem;margin-top:0.3rem;"></video>`;
      card.addEventListener('contextmenu', (ev) => {
        ev.preventDefault();
        callbacks.showContextMenu?.(ev.clientX, ev.clientY, buildMediaContextActions(bookSlug, filename, v.name));
      });
      body.appendChild(card);
    }
    return;
  }

  if (tab === 'files') {
    const files = allAtts.filter(
      (a) =>
        a.kind !== 'voice' &&
        a.kind !== 'image' &&
        a.kind !== 'video' &&
        !/\.(opus|mp3|m4a|ogg|wav|png|jpe?g|webp|gif|svg|avif|mp4|webm|mkv)$/i.test(a.url)
    );
    const links = [];
    const urlRe = /https?:\/\/[^\s)<>"]+/g;
    for (const m of entry.messages || []) {
      for (const match of (m.body || '').matchAll(urlRe)) {
        links.push({ url: match[0], msgId: m.id });
      }
    }
    if (!files.length && !links.length) {
      body.innerHTML = '<div class="muted">No attached files or external links in this topic.</div>';
      return;
    }
    for (const f of files) {
      const filename = f.url.replace(/^media\//, '');
      const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
      const a = document.createElement('a');
      a.className = 'insp-item';
      a.href = src;
      a.download = f.name;
      a.style.textDecoration = 'none';
      a.style.color = 'inherit';
      a.innerHTML = `<strong>📎 ${escapeHtml(f.name)}</strong><span class="sub">Download attachment</span>`;
      body.appendChild(a);
    }
    for (const l of links) {
      const a = document.createElement('a');
      a.className = 'insp-item';
      a.href = l.url;
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      a.style.textDecoration = 'none';
      a.style.color = 'var(--accent)';
      a.innerHTML = `<strong style="word-break:break-all;">🌐 ${escapeHtml(l.url)}</strong>`;
      body.appendChild(a);
    }
    return;
  }

  if (tab === 'backlinks') {
    const bls = state.backlinks?.[entry.slug] || [];
    if (!bls.length) {
      body.innerHTML =
        '<div class="muted">No other topics link to this topic yet. Mention it anywhere using <code>[[' +
        escapeHtml(entry.slug) +
        ']]</code> to connect your wiki graph!</div>';
      return;
    }
    for (const bl of bls) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'insp-item';
      b.innerHTML = `
        <strong>${escapeHtml(bl.source_icon)} ${escapeHtml(bl.source_title)}</strong>
        <span class="sub">${escapeHtml(bl.snippet)}</span>
      `;
      b.addEventListener('click', () => callbacks.jumpToTopic(bl.source_slug, bl.message_id));
      body.appendChild(b);
    }
  }
}
