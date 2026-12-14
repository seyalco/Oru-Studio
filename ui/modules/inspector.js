// Right-side Topic Inspector Drawer (Telegram Contact/Channel Info + Obsidian Backlinks).

import { api, escapeHtml, formatRelativeTime, openLightbox } from './api.js';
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
          <div style="display:flex;justify-content:space-between;align-items:center;">
            <strong>🎙️ ${escapeHtml(v.name)}</strong>
            <button type="button" class="tiny-btn">Jump</button>
          </div>
          ${v.msg.body ? `<span class="sub">${escapeHtml(v.msg.body.slice(0, 95))}</span>` : ''}
          <audio controls preload="none" src="${src}" style="width:100%;height:32px;margin-top:0.25rem;"></audio>
        `;
        card.querySelector('button').addEventListener('click', () => callbacks.scrollToMessage(v.msg.id));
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
