const I18N = {
  fa: {
    newBook: '+ کتابچه',
    modeNotebook: '💬 دفترچه / چت',
    modeViewer: '📖 نمایشگر داخلی',
    modePublish: '☁️ سابسکرایب و خروجی',
    modeLan: '📱 موبایل (LAN)',
    modeSettings: '⚙️ تنظیمات',
    createEntry: 'ساخت مدخل',
    emptyChat: 'یک مدخل انتخاب کنید یا بسازید تا ویس با کپشن ضبط کنید، تصویر بفرستید و بلوک‌های تعاملی بنویسید.',
    copyAi: 'کپی برای AI',
    openInViewer: 'مشاهده .oru',
    send: 'ارسال',
    rebuildViewer: 'ساخت و بارگذاری .oru',
    pubTitle: 'لینک سابسکرایب و همگام‌سازی خودکار (rclone / پوشه سینک)',
    pubDesc: 'سورس اصلی کتابچه امن روی سیستم شما می‌ماند؛ تنها فایل کامپایل‌شده .oru و oru-feed.json آپلود می‌شود تا در همه دستگاه‌هایتان با یک کلیک در Oru Viewer آپدیت شود.',
    savePubCfg: 'ذخیره تنظیمات سابسکرایب',
    runPubTitle: 'خروجی و آپدیت سابسکرایب',
    publishNow: '🚀 خروجی و آپدیت سابسکرایب',
    lanTitle: 'ویرایش و ضبط ویس با گوشی روی شبکه محلی (LAN)',
    lanDesc: 'ساخت قالب Astro و آرشیو روی دسکتاپ می‌ماند و از گوشی روی همان وای‌فای با لینک امن یک‌بارجفت‌شونده به دفترچه دسترسی دارید.',
  },
  en: {
    newBook: '+ Book',
    modeNotebook: '💬 Notebook',
    modeViewer: '📖 Built-in Viewer',
    modePublish: '☁️ Publish & Sub',
    modeLan: '📱 Mobile LAN',
    modeSettings: '⚙️ Settings',
    createEntry: 'Create Entry',
    emptyChat: 'Select or create an entry to record captioned voice memos, attach images, and compose rich wiki blocks.',
    copyAi: 'Copy for AI',
    openInViewer: 'View .oru',
    send: 'Send',
    rebuildViewer: 'Compile & Reload .oru',
    pubTitle: 'Subscription Link & Remote Sync (rclone / Synced Folder)',
    pubDesc: 'Your raw notebook stays private on desktop. Publish only the compiled .oru + oru-feed.json so every device updates in one click inside Oru Viewer.',
    savePubCfg: 'Save Sync Settings',
    runPubTitle: 'Export & Update Subscription Now',
    publishNow: '🚀 Export & Update Subscription',
    lanTitle: 'Mobile Editing over Local Network (LAN Companion)',
    lanDesc: 'Keep Astro and your workspace on desktop while recording voice memos and editing entries from your phone on the same Wi-Fi using a token-gated pairing URL.',
  },
};

const state = {
  lang: localStorage.getItem('oru-studio-lang') || 'en',
  theme: localStorage.getItem('oru-studio-theme') || 'dark',
  books: [],
  book: null,
  entrySlug: null,
  pendingMedia: null, // { kind, media_url, media_name }
  mediaRecorder: null,
  recChunks: [],
  recTimer: null,
  recSeconds: 0,
  viewerManifest: null,
};

async function api(url, opts = {}) {
  const res = await fetch(url, {
    headers: { 'Content-Type': 'application/json', ...(opts.headers || {}) },
    ...opts,
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = text; }
  if (!res.ok) throw new Error(data?.error || data || `HTTP ${res.status}`);
  return data;
}

function escapeHtml(s) {
  return String(s || '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
}

function arrayBufferToBase64(buf) {
  const bytes = new Uint8Array(buf);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(bin);
}

function applyLang(lang) {
  state.lang = lang === 'fa' ? 'fa' : 'en';
  localStorage.setItem('oru-studio-lang', state.lang);
  document.documentElement.lang = state.lang;
  document.documentElement.dir = state.lang === 'fa' ? 'rtl' : 'ltr';
  const sel = document.getElementById('uiLangSelect');
  if (sel) sel.value = state.lang;
  const dict = I18N[state.lang];
  document.querySelectorAll('[data-i18n]').forEach((el) => {
    const k = el.getAttribute('data-i18n');
    if (dict[k]) el.textContent = dict[k];
  });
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

function switchMode(mode) {
  document.querySelectorAll('.mode-btn').forEach((b) => b.classList.toggle('active', b.dataset.mode === mode));
  document.querySelectorAll('.mode-view').forEach((v) => v.classList.toggle('active', v.id === `mode-${mode}`));
  if (mode === 'viewer') compileAndLoadViewer();
  if (mode === 'lan') refreshLanStatus();
}

async function init() {
  state.books = await api('/api/books');
  const sel = document.getElementById('bookSelect');
  sel.innerHTML = state.books.length
    ? state.books.map((b) => `<option value="${escapeHtml(b.slug)}">${escapeHtml(b.title)}</option>`).join('')
    : '<option value="">(No books yet)</option>';

  if (state.books.length) {
    const target = state.book?.meta?.slug && state.books.some((b) => b.slug === state.book.meta.slug)
      ? state.book.meta.slug
      : state.books[0].slug;
    sel.value = target;
    await loadBook(target);
  }
}

async function loadBook(slug) {
  if (!slug) return;
  state.book = await api(`/api/books/${encodeURIComponent(slug)}`);
  renderEntriesList();
  populateForms();
  if (state.book.entries.length) {
    const nextEntry = state.entrySlug && state.book.entries.some((e) => e.slug === state.entrySlug)
      ? state.entrySlug
      : state.book.entries[0].slug;
    selectEntry(nextEntry);
  } else {
    state.entrySlug = null;
    document.getElementById('chatActive').hidden = true;
    document.getElementById('chatEmpty').hidden = false;
  }
}

function renderEntriesList() {
  const list = document.getElementById('entriesList');
  const q = (document.getElementById('entrySearch').value || '').trim().toLowerCase();
  const entries = (state.book?.entries || []).filter((e) => {
    if (!q) return true;
    return e.title.toLowerCase().includes(q) || (e.tags || []).some((t) => t.toLowerCase().includes(q));
  });

  list.innerHTML = '';
  for (const e of entries) {
    const last = e.messages[e.messages.length - 1];
    const preview = last ? (last.media_name ? `📎 ${last.media_name} ${last.body}` : last.body) : 'Empty entry';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `entry-row ${state.entrySlug === e.slug ? 'active' : ''}`;
    btn.innerHTML = `
      <div class="entry-row-top">
        <strong>${e.pinned ? '📌 ' : ''}${escapeHtml(e.icon)} ${escapeHtml(e.title)}</strong>
        <span class="sub">${e.messages.length}</span>
      </div>
      <div class="entry-preview">${escapeHtml(preview.slice(0, 80))}</div>
    `;
    btn.addEventListener('click', () => selectEntry(e.slug));
    list.appendChild(btn);
  }
}

function selectEntry(slug) {
  state.entrySlug = slug;
  const entry = state.book.entries.find((e) => e.slug === slug);
  if (!entry) return;

  document.getElementById('chatEmpty').hidden = true;
  document.getElementById('chatActive').hidden = false;
  document.getElementById('activeEntryTitle').textContent = `${entry.icon} ${entry.title}`;
  document.getElementById('activeEntryMeta').textContent = `${entry.slug} · ${entry.locale} · ${(entry.tags || []).map((t) => '#' + t).join(' ')}`;
  document.getElementById('pinEntryBtn').textContent = entry.pinned ? '📌 Pinned' : '📌 Pin';

  renderEntriesList();
  renderMessageStream(entry);
}

function renderMessageStream(entry) {
  const stream = document.getElementById('messageStream');
  stream.innerHTML = '';
  const bookSlug = state.book.meta.slug;

  for (const msg of entry.messages || []) {
    const el = document.createElement('article');
    el.className = 'bubble';

    let mediaHtml = '';
    if (msg.media_url) {
      const filename = msg.media_url.replace(/^media\//, '');
      const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
      if (msg.kind === 'voice' || /\.(opus|mp3|m4a|ogg|wav)$/i.test(filename)) {
        mediaHtml = `<div class="bubble-media"><div class="sub">🎙️ ${escapeHtml(msg.media_name || filename)}</div><audio controls src="${src}"></audio></div>`;
      } else if (msg.kind === 'image' || /\.(png|jpe?g|webp|gif|svg|avif)$/i.test(filename)) {
        mediaHtml = `<div class="bubble-media"><img src="${src}" alt="${escapeHtml(msg.media_name || filename)}" /></div>`;
      } else if (msg.kind === 'video' || /\.(mp4|webm|mkv)$/i.test(filename)) {
        mediaHtml = `<div class="bubble-media"><video controls src="${src}"></video></div>`;
      } else {
        mediaHtml = `<div class="bubble-media"><a href="${src}" download>📎 ${escapeHtml(msg.media_name || filename)}</a></div>`;
      }
    }

    el.innerHTML = `
      ${mediaHtml}
      <div class="bubble-body">${escapeHtml(msg.body)}</div>
      <div class="bubble-foot">
        <span>${escapeHtml(msg.created_at)} · ${escapeHtml(msg.kind)}</span>
        <div class="bubble-actions">
          <button type="button" class="tiny-btn edit-msg">Edit</button>
          <button type="button" class="tiny-btn danger del-msg">Delete</button>
        </div>
      </div>
    `;

    el.querySelector('.edit-msg').addEventListener('click', async () => {
      const updated = prompt('Edit message / caption:', msg.body);
      if (updated === null) return;
      await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`, {
        method: 'PUT',
        body: JSON.stringify({ body: updated }),
      });
      await loadBook(bookSlug);
    });

    el.querySelector('.del-msg').addEventListener('click', async () => {
      if (!confirm('Delete this block?')) return;
      await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`, {
        method: 'DELETE',
      });
      await loadBook(bookSlug);
    });

    stream.appendChild(el);
  }
  stream.scrollTop = stream.scrollHeight;
}

function setPendingAttachment(att) {
  state.pendingMedia = att;
  const bar = document.getElementById('pendingAttachment');
  if (!att) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  document.getElementById('pendingLabel').textContent = `Ready to send (${att.kind}): ${att.media_name} — add a caption below and click Send!`;
}

async function uploadMediaBlob(filename, blob, kindHint = 'file') {
  const buf = await blob.arrayBuffer();
  const item = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/media`, {
    method: 'POST',
    body: JSON.stringify({
      filename,
      bytes_base64: arrayBufferToBase64(buf),
    }),
  });
  const kind = kindHint === 'voice' ? 'voice' : (item.kind === 'audio' ? 'voice' : item.kind);
  setPendingAttachment({ kind, media_url: item.relative_url, media_name: item.filename });
}

// Live Browser Voice Recorder (MediaRecorder)
document.getElementById('recordVoiceBtn').addEventListener('click', async () => {
  const btn = document.getElementById('recordVoiceBtn');
  if (!state.book || !state.entrySlug) return;

  if (state.mediaRecorder && state.mediaRecorder.state === 'recording') {
    state.mediaRecorder.stop();
    clearInterval(state.recTimer);
    btn.classList.remove('recording');
    btn.textContent = '🎙️';
    return;
  }

  if (!navigator.mediaDevices?.getUserMedia) {
    // Graceful fallback to native mobile audio capture when over plain HTTP LAN
    document.getElementById('mobileVoiceCapture').click();
    return;
  }

  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const mime = MediaRecorder.isTypeSupported('audio/ogg;codecs=opus')
      ? 'audio/ogg;codecs=opus'
      : (MediaRecorder.isTypeSupported('audio/webm;codecs=opus') ? 'audio/webm;codecs=opus' : '');
    const rec = mime ? new MediaRecorder(stream, { mimeType: mime }) : new MediaRecorder(stream);
    state.recChunks = [];
    state.recSeconds = 0;
    rec.ondataavailable = (e) => { if (e.data.size > 0) state.recChunks.push(e.data); };
    rec.onstop = async () => {
      stream.getTracks().forEach((t) => t.stop());
      const ext = mime.includes('ogg') ? 'ogg' : 'webm';
      const blob = new Blob(state.recChunks, { type: mime || 'audio/webm' });
      const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
      await uploadMediaBlob(`voice-${ts}.${ext}`, blob, 'voice');
    };
    rec.start();
    state.mediaRecorder = rec;
    btn.classList.add('recording');
    btn.textContent = '⏹ 0s';
    state.recTimer = setInterval(() => {
      state.recSeconds += 1;
      btn.textContent = `⏹ ${state.recSeconds}s`;
    }, 1000);
  } catch (err) {
    alert(`Microphone unavailable (${err.message}). Try the 🎤 mobile capture button.`);
  }
});

document.getElementById('mobileVoiceCapture').addEventListener('change', async (ev) => {
  const file = ev.target.files?.[0];
  if (!file || !state.book) return;
  const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
  const ext = (file.name.split('.').pop() || 'm4a').toLowerCase();
  await uploadMediaBlob(`voice-${ts}.${ext}`, file, 'voice');
  ev.target.value = '';
});

document.getElementById('attachMediaInput').addEventListener('change', async (ev) => {
  const file = ev.target.files?.[0];
  if (!file || !state.book) return;
  await uploadMediaBlob(file.name, file, 'file');
  ev.target.value = '';
});

document.getElementById('clearPendingBtn').addEventListener('click', () => setPendingAttachment(null));

document.getElementById('toggleCompBtn').addEventListener('click', () => {
  const bar = document.getElementById('componentBar');
  bar.hidden = !bar.hidden;
});

document.querySelectorAll('[data-tpl]').forEach((btn) => {
  btn.addEventListener('click', () => {
    const ta = document.getElementById('composerInput');
    const otherEntry = (state.book?.entries || []).find((e) => e.slug !== state.entrySlug);
    const sampleSlug = otherEntry ? otherEntry.slug : 'journal-start';
    const map = {
      callout: `:::callout tip | Key Note\nWrite your highlighted note here.\n:::\n`,
      quote: `:::quote glow | Attribution\nInsert a memorable quote or reference here.\n:::\n`,
      quiz: `:::quiz q-${Date.now().toString().slice(-3)} | Your interactive question? | 0\n- Correct answer | Well done! Explanation here.\n- Another option | Try again.\n:::\n`,
      spoiler: `:::spoiler Click to reveal\nHidden answer or details go here.\n:::\n`,
      code: `\`\`\`bash\noru-maker inspect ./book.oru\n\`\`\`\n`,
      table: `:::table\nFeature | Traditional | Oru Studio\nVoice Notes | Separate app + manual rename | Direct capture + caption inside .oru\nSync | Manual copy | One-click subscription update\n:::\n`,
      wiki: `See related entry: [[${sampleSlug}|Related Note]]`,
      embed: `:::embed https://www.youtube-nocookie.com/embed/VIDEO_ID | Video Walkthrough\n`,
    };
    ta.value += (ta.value ? '\n' : '') + (map[btn.dataset.tpl] || '');
    ta.focus();
  });
});

document.getElementById('composerForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book || !state.entrySlug) return;
  const input = document.getElementById('composerInput');
  const body = input.value.trim();
  const att = state.pendingMedia;
  if (!body && !att) return;

  const kind = att ? att.kind : (body.includes(':::') ? 'component' : 'text');
  await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}/messages`, {
    method: 'POST',
    body: JSON.stringify({
      kind,
      body,
      media_url: att?.media_url || null,
      media_name: att?.media_name || null,
    }),
  });
  input.value = '';
  setPendingAttachment(null);
  await loadBook(state.book.meta.slug);
});

document.getElementById('composerInput').addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
    e.preventDefault();
    document.getElementById('composerForm').requestSubmit();
  }
});

// BUILT-IN ORU VIEWER + postMessage RPC BRIDGE
async function compileAndLoadViewer() {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  const res = await api(`/api/books/${encodeURIComponent(slug)}/build-viewer`, { method: 'POST' });
  state.viewerManifest = res.manifest;
  document.getElementById('viewerHashInfo').textContent = `${(res.size_bytes / 1024).toFixed(1)} KB · sha256:${res.sha256.slice(0, 12)}`;

  const locSel = document.getElementById('viewerLocaleSelect');
  const locs = Object.entries(res.manifest.locales || {});
  if (locs.length > 1) {
    locSel.hidden = false;
    locSel.innerHTML = locs.map(([c, l]) => `<option value="${escapeHtml(l.entry)}">${escapeHtml(l.label)} (${escapeHtml(c)})</option>`).join('');
  } else {
    locSel.hidden = true;
  }

  const tocSel = document.getElementById('viewerTocSelect');
  const tocs = res.manifest.toc || [];
  if (tocs.length) {
    tocSel.hidden = false;
    tocSel.innerHTML = `<option value="${escapeHtml(res.entry)}">Home / فهرست اصلی</option>` +
      tocs.map((t) => `<option value="${escapeHtml(t.path)}">${escapeHtml(t.title)}</option>`).join('');
  } else {
    tocSel.hidden = true;
  }

  loadViewerPath(res.entry);
}

function loadViewerPath(archivePath) {
  if (!state.book) return;
  const slug = state.book.meta.slug;
  const clean = String(archivePath || '').replace(/^\/+/, '');
  document.getElementById('builtinViewerFrame').src = `/viewer/${encodeURIComponent(slug)}/${clean}`;
}

window.addEventListener('message', async (ev) => {
  const frame = document.getElementById('builtinViewerFrame');
  if (!frame || ev.source !== frame.contentWindow || !state.book) return;
  const msg = ev.data;
  if (!msg || msg.type !== 'oru:rpc' || typeof msg.id !== 'string') return;
  const slug = state.book.meta.slug;
  const reply = (p) => frame.contentWindow?.postMessage({ type: 'oru:rpc-result', id: msg.id, ...p }, '*');
  try {
    let result = null;
    if (msg.method === 'getState') {
      const d = await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`);
      result = d.value ?? null;
    } else if (msg.method === 'setState') {
      await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`, {
        method: 'PUT',
        body: JSON.stringify({ value: msg.params?.value ?? null }),
      });
    } else if (msg.method === 'deleteState') {
      await api(`/api/viewer/${encodeURIComponent(slug)}/kv/${encodeURIComponent(msg.params?.key || '')}`, { method: 'DELETE' });
    }
    reply({ result });
  } catch (err) {
    reply({ error: err.message });
  }
});

// PUBLISH & SETTINGS FORMS
function populateForms() {
  const m = state.book.meta;
  document.getElementById('setTitle').value = m.title;
  document.getElementById('setDesc').value = m.description || '';
  document.getElementById('setAuthor').value = m.author || '';
  document.getElementById('setEdition').value = m.edition || '0.1.0';
  document.getElementById('setAccent').value = m.accent_color || '#4f46e5';
  document.getElementById('setLocale').value = m.default_locale || 'fa';
  document.getElementById('setOrigins').value = (m.allowed_origins || []).join(', ');

  const p = m.publish || {};
  document.getElementById('pubBaseUrl').value = p.public_base_url || '';
  document.getElementById('pubTransport').value = p.transport || 'none';
  document.getElementById('pubRcloneRemote').value = p.rclone_remote || '';
  document.getElementById('pubLocalDir').value = p.local_target_dir || '';
  document.getElementById('pubAutoBump').checked = p.auto_bump_edition !== false;
  updateTransportVisibility();
}

function updateTransportVisibility() {
  const t = document.getElementById('pubTransport').value;
  document.getElementById('rcloneField').hidden = t !== 'rclone';
  document.getElementById('localDirField').hidden = t !== 'local_folder';
}

document.getElementById('pubTransport').addEventListener('change', updateTransportVisibility);

document.getElementById('publishConfigForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book) return;
  const meta = {
    ...state.book.meta,
    publish: {
      public_base_url: document.getElementById('pubBaseUrl').value.trim(),
      transport: document.getElementById('pubTransport').value,
      rclone_remote: document.getElementById('pubRcloneRemote').value.trim(),
      local_target_dir: document.getElementById('pubLocalDir').value.trim(),
      auto_bump_edition: document.getElementById('pubAutoBump').checked,
    },
  };
  await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, { method: 'PUT', body: JSON.stringify(meta) });
  await loadBook(meta.slug);
  document.getElementById('publishLog').textContent = '✓ Sync settings saved.';
});

document.getElementById('publishRunForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book) return;
  const log = document.getElementById('publishLog');
  log.textContent = 'Building .oru + updating subscription feed...';
  try {
    const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/publish`, {
      method: 'POST',
      body: JSON.stringify({
        mode: document.getElementById('pubMode').value,
        single_html: document.getElementById('pubSingleHtml').checked,
        sync_remote: document.getElementById('pubSyncRemote').checked,
        changelog: document.getElementById('pubChangelog').value.trim() || null,
      }),
    });
    log.textContent = JSON.stringify(res, null, 2);
    if (res.subscribe_link) {
      document.getElementById('subLinkBox').hidden = false;
      document.getElementById('subLinkCode').textContent = res.subscribe_link;
    }
    await loadBook(state.book.meta.slug);
  } catch (err) {
    log.textContent = `Publish failed: ${err.message}`;
  }
});

document.getElementById('copySubLinkBtn').addEventListener('click', () => {
  navigator.clipboard?.writeText(document.getElementById('subLinkCode').textContent || '');
});

// MOBILE LAN STATUS
async function refreshLanStatus() {
  try {
    const st = await api('/api/lan/status');
    renderLanStatus(st);
  } catch (err) {
    document.getElementById('lanStatusText').textContent = err.message;
  }
}

function renderLanStatus(st) {
  document.getElementById('lanStatusText').textContent = st.enabled
    ? `LAN Active on port ${st.port} · Paired sessions: ${st.active_sessions}`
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
}

document.getElementById('enableLanBtn').addEventListener('click', async () => {
  try { renderLanStatus(await api('/api/lan/enable', { method: 'POST' })); }
  catch (err) { alert(err.message); }
});

document.getElementById('disableLanBtn').addEventListener('click', async () => {
  try { renderLanStatus(await api('/api/lan/disable', { method: 'POST' })); }
  catch (err) { alert(err.message); }
});

document.getElementById('copyLanUrlBtn').addEventListener('click', () => {
  navigator.clipboard?.writeText(document.getElementById('lanPairUrl').textContent || '');
});

// NAVIGATION & ENTRY CONTROLS
document.querySelectorAll('.mode-btn').forEach((b) => b.addEventListener('click', () => switchMode(b.dataset.mode)));
document.getElementById('uiLangSelect').addEventListener('change', (e) => applyLang(e.target.value));
document.getElementById('themeToggle').addEventListener('click', () => applyTheme(state.theme === 'dark' ? 'light' : 'dark'));
document.getElementById('bookSelect').addEventListener('change', (e) => loadBook(e.target.value));
document.getElementById('entrySearch').addEventListener('input', renderEntriesList);

document.getElementById('newBookBtn').addEventListener('click', () => document.getElementById('newBookDialog').showModal());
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
  await init();
});

document.getElementById('newEntryBtn').addEventListener('click', () => {
  const f = document.getElementById('newEntryForm');
  f.hidden = !f.hidden;
});

document.getElementById('newEntryForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book) return;
  const title = document.getElementById('neTitle').value.trim();
  const slug = `entry-${Date.now().toString(36)}`;
  const tags = document.getElementById('neTags').value.split(',').map((t) => t.trim()).filter(Boolean);
  const created = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries`, {
    method: 'POST',
    body: JSON.stringify({
      slug,
      title,
      locale: document.getElementById('neLocale').value,
      pinned: false,
      icon: document.getElementById('neIcon').value.trim() || '📓',
      tags,
      messages: [],
      created_at: '',
      updated_at: '',
    }),
  });
  document.getElementById('newEntryForm').reset();
  document.getElementById('newEntryForm').hidden = true;
  state.entrySlug = created.slug;
  await loadBook(state.book.meta.slug);
});

document.getElementById('pinEntryBtn').addEventListener('click', async () => {
  if (!state.book || !state.entrySlug) return;
  await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}/pin`, { method: 'POST' });
  await loadBook(state.book.meta.slug);
});

document.getElementById('copyAiBtn').addEventListener('click', async () => {
  if (!state.book || !state.entrySlug) return;
  const res = await fetch(`/api/books/${encodeURIComponent(state.book.meta.slug)}/ai-export?entry=${encodeURIComponent(state.entrySlug)}`);
  const md = await res.text();
  await navigator.clipboard?.writeText(md);
  const btn = document.getElementById('copyAiBtn');
  const orig = btn.textContent;
  btn.textContent = '✓ Copied!';
  setTimeout(() => (btn.textContent = orig), 1400);
});

document.getElementById('quickViewBtn').addEventListener('click', () => switchMode('viewer'));

document.getElementById('delEntryBtn').addEventListener('click', async () => {
  if (!state.book || !state.entrySlug) return;
  if (!confirm('Delete this entire entry and all its messages?')) return;
  await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/entries/${encodeURIComponent(state.entrySlug)}`, { method: 'DELETE' });
  state.entrySlug = null;
  await loadBook(state.book.meta.slug);
});

document.getElementById('rebuildViewerBtn').addEventListener('click', compileAndLoadViewer);
document.getElementById('viewerLocaleSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
document.getElementById('viewerTocSelect').addEventListener('change', (e) => loadViewerPath(e.target.value));
document.getElementById('vpDesktopBtn').addEventListener('click', () => {
  document.getElementById('builtinViewerFrame').classList.remove('mobile-preview');
  document.getElementById('vpDesktopBtn').classList.add('active-pill');
  document.getElementById('vpMobileBtn').classList.remove('active-pill');
});
document.getElementById('vpMobileBtn').addEventListener('click', () => {
  document.getElementById('builtinViewerFrame').classList.add('mobile-preview');
  document.getElementById('vpMobileBtn').classList.add('active-pill');
  document.getElementById('vpDesktopBtn').classList.remove('active-pill');
});

document.getElementById('bookSettingsForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book) return;
  const origins = document.getElementById('setOrigins').value.split(',').map((s) => s.trim()).filter(Boolean);
  const meta = {
    ...state.book.meta,
    title: document.getElementById('setTitle').value.trim(),
    description: document.getElementById('setDesc').value.trim(),
    author: document.getElementById('setAuthor').value.trim(),
    edition: document.getElementById('setEdition').value.trim(),
    accent_color: document.getElementById('setAccent').value,
    default_locale: document.getElementById('setLocale').value,
    allowed_origins: origins,
  };
  await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, { method: 'PUT', body: JSON.stringify(meta) });
  document.getElementById('settingsSavedMsg').textContent = '✓ Saved';
  await loadBook(meta.slug);
});

applyLang(state.lang);
applyTheme(state.theme);
init();

// Graceful desktop lifecycle: keep server alive while any Studio tab is open,
// notify cleanly on tab close, and allow explicit 1-click Quit.
const sendHeartbeat = () => {
  fetch('/api/heartbeat', { method: 'POST', keepalive: true }).catch(() => {});
};
sendHeartbeat();
setInterval(sendHeartbeat, 5000);
window.addEventListener('pagehide', () => {
  navigator.sendBeacon?.('/api/tab-closing');
});

document.getElementById('quitStudioBtn')?.addEventListener('click', async () => {
  if (!confirm('Close Oru Studio and stop the local server?')) return;
  try {
    await fetch('/api/shutdown', { method: 'POST' });
  } catch {}
  document.body.innerHTML = '<main style="padding:3rem;text-align:center;font-family:system-ui,sans-serif;"><h2>Oru Studio stopped cleanly.</h2><p>You can close this tab or reopen Oru Studio anytime from your Applications menu.</p></main>';
});
