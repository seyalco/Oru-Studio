const I18N = {
  fa: {
    newBook: '+ کتاب جدید',
    create: 'ساخت کتاب',
    yourBooks: 'کتاب‌های شما',
    emptyHint: 'اولین کتابچه تعاملی .oru یا آرشیو شخصی خود را از منوی کناری بسازید — بدون نیاز به Node.js یا سرور ابری.',
    tabChapters: 'فصل‌ها',
    tabNotes: 'یادداشت‌های کوتاه',
    tabMedia: 'خزانه مدیا (آفلاین)',
    tabPreview: 'پیش‌نمایش زنده',
    tabExport: 'خروجی .oru',
    tabSettings: 'تنظیمات کتاب',
    addChapter: '+ فصل جدید',
    saveChapter: 'ذخیره فصل',
    delete: 'حذف',
    newNote: 'ثبت یادداشت کوتاه / Thread',
    saveNote: 'افزودن یادداشت',
    mediaVaultTitle: 'خزانه مدیا محلی (ذخیره مستقیم درون .oru بدون نیاز به R2)',
    mediaVaultHint: 'ویس (.opus/.mp3/.m4a)، تصویر (.webp/.png/.jpg) یا ویدیو (.mp4/.webm) آپلود کنید تا در public/media ذخیره و با حالت STORE درون فایل .oru بسته‌بندی شود.',
    uploadMedia: '+ آپلود ویس / تصویر / ویدیو',
    refreshPreview: 'به‌روزرسانی پیش‌نمایش',
    exportTitle: 'تولید فایل تعاملی .oru (توسط Oru-Maker-Core)',
    buildMode: 'موتور ساخت',
    alsoSingleHtml: 'تولید هم‌زمان فایل مستقل .html (برای اشتراک سریع در مرورگر)',
    exportNow: 'ساخت و خروجی .oru',
    bookSettings: 'مشخصات کتاب و دسترسی‌های امبد خارجی',
    saveSettings: 'ذخیره تنظیمات',
  },
  en: {
    newBook: '+ New Book',
    create: 'Create Book',
    yourBooks: 'Your Books',
    emptyHint: 'Create your first interactive .oru book or personal archive from the sidebar — zero Node.js or cloud buckets required.',
    tabChapters: 'Chapters',
    tabNotes: 'Notes / Threads',
    tabMedia: 'Media Vault',
    tabPreview: 'Live Preview',
    tabExport: 'Export .oru',
    tabSettings: 'Book Settings',
    addChapter: '+ New Chapter',
    saveChapter: 'Save Chapter',
    delete: 'Delete',
    newNote: 'Quick Note / Thread Entry',
    saveNote: 'Add Note',
    mediaVaultTitle: 'Local Media Vault (Bundled Offline Inside .oru)',
    mediaVaultHint: 'Upload voice notes (.opus/.mp3/.m4a), images (.webp/.png/.jpg), videos (.mp4/.webm), or attachments. Stored in public/media/ and packed STORE inside .oru.',
    uploadMedia: '+ Upload Voice / Image / Video',
    refreshPreview: 'Refresh Preview',
    exportTitle: 'Export Interactive .oru Archive (via Oru-Maker-Core)',
    buildMode: 'Build Engine',
    alsoSingleHtml: 'Also export standalone single-file .html handout',
    exportNow: 'Build & Export .oru',
    bookSettings: 'Book Identity & External Embed Permissions',
    saveSettings: 'Save Settings',
  },
};

const state = {
  lang: 'fa',
  theme: 'dark',
  books: [],
  activeBook: null,
  activeChapterSlug: null,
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

function applyLang(lang) {
  state.lang = lang === 'en' ? 'en' : 'fa';
  document.documentElement.lang = state.lang;
  document.documentElement.dir = state.lang === 'fa' ? 'rtl' : 'ltr';
  const dict = I18N[state.lang];
  document.querySelectorAll('[data-i18n]').forEach((el) => {
    const k = el.getAttribute('data-i18n');
    if (dict[k]) el.textContent = dict[k];
  });
}

function applyTheme(t) {
  state.theme = t === 'light' ? 'light' : 'dark';
  document.documentElement.setAttribute('data-theme', state.theme);
}

function escapeHtml(s) {
  return String(s || '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
}

function arrayBufferToBase64(buffer) {
  const bytes = new Uint8Array(buffer);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(bin);
}

async function loadWorkspace() {
  const ws = await api('/api/workspace');
  document.getElementById('workspacePath').textContent = ws.workspace_dir;
  state.books = await api('/api/books');
  renderBooksSidebar();
  if (state.books.length && !state.activeBook) {
    await selectBook(state.books[0].slug);
  }
}

function renderBooksSidebar() {
  const list = document.getElementById('booksList');
  list.innerHTML = '';
  for (const b of state.books) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `book-item ${state.activeBook?.meta?.slug === b.slug ? 'active' : ''}`;
    btn.innerHTML = `<div>${escapeHtml(b.title)}</div><div class="sub">${escapeHtml(b.slug)} · v${escapeHtml(b.edition)}</div>`;
    btn.addEventListener('click', () => selectBook(b.slug));
    list.appendChild(btn);
  }
}

async function selectBook(slug) {
  state.activeBook = await api(`/api/books/${encodeURIComponent(slug)}`);
  document.getElementById('emptyStudio').hidden = true;
  document.getElementById('bookWorkspace').hidden = false;

  const m = state.activeBook.meta;
  document.getElementById('activeBookTitle').textContent = m.title;
  document.getElementById('activeBookMeta').textContent = `${m.id} · v${m.edition} · ${state.activeBook.path}`;

  renderBooksSidebar();
  renderChapters();
  renderNotes();
  renderMedia();
  populateMetaForm();
}

function renderChapters() {
  const list = document.getElementById('chaptersList');
  const chapters = state.activeBook.chapters || [];
  list.innerHTML = '';
  for (const ch of chapters) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `book-item ${state.activeChapterSlug === ch.slug ? 'active' : ''}`;
    btn.innerHTML = `<div>${escapeHtml(ch.title)}</div><div class="sub">${escapeHtml(ch.locale)} · #${ch.order}</div>`;
    btn.addEventListener('click', () => loadChapterIntoEditor(ch));
    list.appendChild(btn);
  }
  if (chapters.length && !chapters.some((c) => c.slug === state.activeChapterSlug)) {
    loadChapterIntoEditor(chapters[0]);
  }
}

function loadChapterIntoEditor(ch) {
  state.activeChapterSlug = ch.slug;
  document.getElementById('chTitle').value = ch.title;
  document.getElementById('chSlug').value = ch.slug;
  document.getElementById('chLocale').value = ch.locale;
  document.getElementById('chOrder').value = ch.order;
  document.getElementById('chBody').value = ch.body;
  renderChapters();
}

function renderNotes() {
  const container = document.getElementById('notesList');
  container.innerHTML = '';
  for (const n of state.activeBook.notes || []) {
    const card = document.createElement('article');
    card.className = 'card';
    card.innerHTML = `
      <div style="display:flex;justify-content:space-between;gap:0.5rem;align-items:center;">
        <strong>${escapeHtml(n.title)}</strong>
        <button class="ghost-btn danger" type="button">✕</button>
      </div>
      <p>${escapeHtml(n.body)}</p>
      <div class="sub">${escapeHtml(n.locale)} · ${(n.tags || []).map((t) => '#' + escapeHtml(t)).join(' ')}</div>
    `;
    card.querySelector('button').addEventListener('click', async () => {
      await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/notes/${encodeURIComponent(n.id)}`, { method: 'DELETE' });
      await selectBook(state.activeBook.meta.slug);
    });
    container.appendChild(card);
  }
}

function renderMedia() {
  const grid = document.getElementById('mediaGrid');
  grid.innerHTML = '';
  const items = state.activeBook.media || [];
  if (!items.length) {
    grid.innerHTML = `<p class="muted">No local media uploaded yet.</p>`;
    return;
  }
  for (const item of items) {
    const card = document.createElement('div');
    card.className = 'media-card';
    const mdSnippet = `![${item.filename}](${item.relative_url})`;
    card.innerHTML = `
      <strong>${escapeHtml(item.filename)}</strong>
      <div class="sub">${escapeHtml(item.kind)} · ${(item.size_bytes / 1024).toFixed(1)} KB</div>
      <code dir="ltr" style="font-size:0.78rem;word-break:break-all;">${escapeHtml(mdSnippet)}</code>
      <div class="action-row">
        <button class="chip-btn insert-media" type="button">Insert in Chapter</button>
        <button class="chip-btn danger del-media" type="button">Delete</button>
      </div>
    `;
    card.querySelector('.insert-media').addEventListener('click', () => {
      const ta = document.getElementById('chBody');
      ta.value += `\n\n${mdSnippet}\n`;
      switchSection('chapters');
    });
    card.querySelector('.del-media').addEventListener('click', async () => {
      await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/media/${encodeURIComponent(item.filename)}`, { method: 'DELETE' });
      await selectBook(state.activeBook.meta.slug);
    });
    grid.appendChild(card);
  }
}

function populateMetaForm() {
  const m = state.activeBook.meta;
  document.getElementById('metaTitle').value = m.title;
  document.getElementById('metaSubtitle').value = m.subtitle || '';
  document.getElementById('metaDesc').value = m.description || '';
  document.getElementById('metaAuthor').value = m.author || '';
  document.getElementById('metaEdition').value = m.edition || '0.1.0';
  document.getElementById('metaAccent').value = m.accent_color || '#4f46e5';
  document.getElementById('metaLocale').value = m.default_locale || 'fa';
  document.getElementById('metaOrigins').value = (m.allowed_origins || []).join(', ');
}

function switchSection(name) {
  document.querySelectorAll('.sec-tab').forEach((b) => b.classList.toggle('active', b.dataset.sec === name));
  document.querySelectorAll('.sec').forEach((s) => s.classList.toggle('active', s.id === `sec-${name}`));
  if (name === 'preview') refreshPreview();
}

async function refreshPreview() {
  if (!state.activeBook) return;
  const res = await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/render-preview`, { method: 'POST' });
  const url = `${res.preview_url}?t=${Date.now()}`;
  document.getElementById('previewFrame').src = url;
  document.getElementById('openPreviewTab').href = url;
}

// Event Listeners
document.getElementById('langToggle').addEventListener('click', () => applyLang(state.lang === 'fa' ? 'en' : 'fa'));
document.getElementById('themeToggle').addEventListener('click', () => applyTheme(state.theme === 'dark' ? 'light' : 'dark'));

document.getElementById('newBookToggle').addEventListener('click', () => {
  const f = document.getElementById('newBookForm');
  f.hidden = !f.hidden;
});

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
  document.getElementById('newBookForm').reset();
  document.getElementById('newBookForm').hidden = true;
  await loadWorkspace();
  await selectBook(created.meta.slug);
});

document.querySelectorAll('.sec-tab').forEach((btn) => {
  btn.addEventListener('click', () => switchSection(btn.dataset.sec));
});

document.getElementById('addChapterBtn').addEventListener('click', () => {
  state.activeChapterSlug = null;
  document.getElementById('chTitle').value = '';
  document.getElementById('chSlug').value = `chapter-${(state.activeBook?.chapters?.length || 0) + 1}`;
  document.getElementById('chOrder').value = (state.activeBook?.chapters?.length || 0) + 1;
  document.getElementById('chBody').value = '';
});

document.querySelectorAll('[data-insert]').forEach((btn) => {
  btn.addEventListener('click', () => {
    const ta = document.getElementById('chBody');
    const snippets = {
      quiz: `\n:::quiz q-${Date.now().toString().slice(-3)} | سوال شما اینجا؟ | 0\n- گزینه درست | آفرین! توضیح پاسخ درست.\n- گزینه نادرست | دوباره تلاش کنید.\n:::\n`,
      spoiler: `\n:::spoiler برای نمایش پاسخ کلیک کنید\nمتن مخفی شما اینجا قرار می‌گیرد.\n:::\n`,
      code: `\n\`\`\`bash\noru-maker inspect ./my-book.oru\n\`\`\`\n`,
      embed: `\n:::embed https://www.youtube-nocookie.com/embed/VIDEO_ID | ویدیوی آموزشی\n`,
    };
    ta.value += snippets[btn.dataset.insert] || '';
  });
});

document.getElementById('chapterForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.activeBook) return;
  const saved = await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/chapters`, {
    method: 'POST',
    body: JSON.stringify({
      slug: document.getElementById('chSlug').value.trim(),
      title: document.getElementById('chTitle').value.trim(),
      locale: document.getElementById('chLocale').value,
      order: Number(document.getElementById('chOrder').value) || 1,
      body: document.getElementById('chBody').value,
      updated_at: '',
    }),
  });
  state.activeChapterSlug = saved.slug;
  document.getElementById('chapterStatus').textContent = '✓ Saved';
  await selectBook(state.activeBook.meta.slug);
});

document.getElementById('deleteChapterBtn').addEventListener('click', async () => {
  if (!state.activeBook || !state.activeChapterSlug) return;
  if (!confirm('Delete this chapter?')) return;
  await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/chapters/${encodeURIComponent(state.activeChapterSlug)}`, { method: 'DELETE' });
  state.activeChapterSlug = null;
  await selectBook(state.activeBook.meta.slug);
});

document.getElementById('noteForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.activeBook) return;
  const tags = document.getElementById('noteTags').value.split(',').map((t) => t.trim()).filter(Boolean);
  await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/notes`, {
    method: 'POST',
    body: JSON.stringify({
      id: `note-${Date.now()}`,
      title: document.getElementById('noteTitle').value.trim(),
      locale: document.getElementById('noteLocale').value,
      tags,
      body: document.getElementById('noteBody').value.trim(),
      created_at: '',
    }),
  });
  document.getElementById('noteForm').reset();
  await selectBook(state.activeBook.meta.slug);
});

document.getElementById('mediaUploadInput').addEventListener('change', async (ev) => {
  if (!state.activeBook) return;
  const status = document.getElementById('mediaStatus');
  for (const file of Array.from(ev.target.files || [])) {
    status.textContent = `Uploading ${file.name}...`;
    const buf = await file.arrayBuffer();
    await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/media`, {
      method: 'POST',
      body: JSON.stringify({
        filename: file.name,
        bytes_base64: arrayBufferToBase64(buf),
      }),
    });
  }
  status.textContent = '✓ Uploaded to public/media/';
  ev.target.value = '';
  await selectBook(state.activeBook.meta.slug);
});

document.getElementById('refreshPreviewBtn').addEventListener('click', refreshPreview);

document.getElementById('exportForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.activeBook) return;
  const out = document.getElementById('exportOutput');
  out.textContent = 'Packaging via Oru-Maker-Core...';
  try {
    const res = await api(`/api/books/${encodeURIComponent(state.activeBook.meta.slug)}/export`, {
      method: 'POST',
      body: JSON.stringify({
        mode: document.getElementById('expMode').value,
        single_html: document.getElementById('expSingleHtml').checked,
        feed_download_url: document.getElementById('expFeedUrl').value.trim() || null,
        changelog: document.getElementById('expChangelog').value.trim() || null,
      }),
    });
    out.textContent = JSON.stringify(res, null, 2);
  } catch (err) {
    out.textContent = `Export failed: ${err.message}`;
  }
});

document.getElementById('metaForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.activeBook) return;
  const origins = document.getElementById('metaOrigins').value.split(',').map((s) => s.trim()).filter(Boolean);
  const meta = {
    ...state.activeBook.meta,
    title: document.getElementById('metaTitle').value.trim(),
    subtitle: document.getElementById('metaSubtitle').value.trim(),
    description: document.getElementById('metaDesc').value.trim(),
    author: document.getElementById('metaAuthor').value.trim(),
    edition: document.getElementById('metaEdition').value.trim(),
    accent_color: document.getElementById('metaAccent').value,
    default_locale: document.getElementById('metaLocale').value,
    allowed_origins: origins,
  };
  await api(`/api/books/${encodeURIComponent(meta.slug)}/meta`, {
    method: 'PUT',
    body: JSON.stringify(meta),
  });
  document.getElementById('metaStatus').textContent = '✓ Saved';
  await selectBook(meta.slug);
});

applyLang('fa');
applyTheme('dark');
loadWorkspace();
