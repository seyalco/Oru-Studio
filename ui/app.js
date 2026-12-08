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
  editMode: localStorage.getItem('oru-studio-edit-mode') || 'instant', // 'instant' | 'textmaker'
  books: [],
  book: null,
  entrySlug: null,
  pendingMedia: null, // { kind, media_url, media_name }
  mediaRecorder: null,
  recChunks: [],
  recTimer: null,
  recSeconds: 0,
  viewerManifest: null,
  // Instant inline edit & undo state
  inlineEditId: null,
  undoDelete: null, // { bookSlug, entrySnapshot, timer }
  // Text-Maker MDX Studio state
  tmMsgId: null,
  tmDirty: false,
  tmView: localStorage.getItem('oru-studio-tm-view') || 'split', // 'split' | 'write' | 'preview'
  tmCategory: 'all',
  tmActiveBuilder: null,
  tmPreviewTimer: null,
  tmSelStart: 0,
  tmSelEnd: 0,
};

// Interactive MDX Component Catalog for Text-Maker Studio
const TM_COMPONENTS = [
  // CARDS
  {
    id: 'callout',
    cat: 'cards',
    icon: '💡',
    label: 'Callout',
    fields: [
      { key: 'type', label: 'Style', type: 'select', options: ['tip', 'note', 'warning', 'important', 'success'], default: 'tip' },
      { key: 'title', label: 'Title', type: 'text', default: 'Key Note' },
      { key: 'body', label: 'Content (Markdown / inline MDX)', type: 'textarea', spanFull: true, default: 'Write your highlighted insight here.' },
    ],
    build: (v) => `<Callout type="${v.type}" title="${v.title}">\n${v.body}\n</Callout>`,
  },
  {
    id: 'quote',
    cat: 'cards',
    icon: '❝',
    label: 'QuoteFrame',
    fields: [
      { key: 'variant', label: 'Variant', type: 'select', options: ['glow', 'minimal'], default: 'glow' },
      { key: 'author', label: 'Author / Source', type: 'text', default: 'Author' },
      { key: 'body', label: 'Quote Text', type: 'textarea', spanFull: true, default: 'Insert a memorable quote or excerpt here.' },
    ],
    build: (v) => `<QuoteFrame variant="${v.variant}" author="${v.author}">\n${v.body}\n</QuoteFrame>`,
  },
  {
    id: 'takeaway',
    cat: 'cards',
    icon: '🎯',
    label: 'Takeaway',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Key Takeaway' },
      { key: 'body', label: 'Summary', type: 'textarea', spanFull: true, default: 'The single most important point to remember.' },
    ],
    build: (v) => `<Takeaway title="${v.title}">\n${v.body}\n</Takeaway>`,
  },
  {
    id: 'definition',
    cat: 'cards',
    icon: '📖',
    label: 'Definition',
    fields: [
      { key: 'term', label: 'Term', type: 'text', default: 'Concept' },
      { key: 'body', label: 'Definition', type: 'textarea', spanFull: true, default: 'Clear, concise explanation of the term.' },
    ],
    build: (v) => `<Definition term="${v.term}">\n${v.body}\n</Definition>`,
  },
  {
    id: 'stat',
    cat: 'cards',
    icon: '📊',
    label: 'Stat',
    fields: [
      { key: 'value', label: 'Value', type: 'text', default: '99.9%' },
      { key: 'label', label: 'Label', type: 'text', default: 'Offline Ready' },
      { key: 'note', label: 'Footnote (optional)', type: 'text', default: 'Zero external servers' },
    ],
    build: (v) => `<Stat value="${v.value}" label="${v.label}" note="${v.note}" />`,
  },
  {
    id: 'progress',
    cat: 'cards',
    icon: '📈',
    label: 'Progress',
    fields: [
      { key: 'label', label: 'Label', type: 'text', default: 'Chapter Progress' },
      { key: 'value', label: 'Current', type: 'text', default: '75' },
      { key: 'max', label: 'Max', type: 'text', default: '100' },
    ],
    build: (v) => `<Progress label="${v.label}" value="${v.value}" max="${v.max}" />`,
  },
  // STRUCTURE
  {
    id: 'steps',
    cat: 'structure',
    icon: '🔢',
    label: 'Steps',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Step-by-Step Guide' },
      { key: 'body', label: 'Steps (one per line: Title | Description)', type: 'textarea', spanFull: true, default: 'Capture quickly | Drop notes or voice memos in Instant mode\nPolish visually | Click any message in Text-Maker to add MDX blocks\nPublish .oru | Sync across all devices with one click' },
    ],
    build: (v) => `<Steps title="${v.title}">\n${v.body}\n</Steps>`,
  },
  {
    id: 'keypoints',
    cat: 'structure',
    icon: '📌',
    label: 'KeyPoints',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Key Points' },
      { key: 'body', label: 'Bullet Items (one per line)', type: 'textarea', spanFull: true, default: '- First key insight\n- Second key insight\n- Third key insight' },
    ],
    build: (v) => `<KeyPoints title="${v.title}">\n${v.body}\n</KeyPoints>`,
  },
  {
    id: 'proscons',
    cat: 'structure',
    icon: '⚖️',
    label: 'ProsCons',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Trade-off Analysis' },
      { key: 'body', label: 'Lines (+ for Pro, - for Con)', type: 'textarea', spanFull: true, default: '+ Fast local offline access\n+ Portable single-file archive\n- Requires initial setup' },
    ],
    build: (v) => `<ProsCons title="${v.title}">\n${v.body}\n</ProsCons>`,
  },
  {
    id: 'timeline',
    cat: 'structure',
    icon: '⏳',
    label: 'Timeline',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Project Timeline' },
      { key: 'body', label: 'Events (Date | Heading | Detail)', type: 'textarea', spanFull: true, default: 'Day 1 | Kickoff | Defined goals and recorded initial voice memo\nDay 3 | Prototype | Built first interactive .oru draft' },
    ],
    build: (v) => `<Timeline title="${v.title}">\n${v.body}\n</Timeline>`,
  },
  {
    id: 'table',
    cat: 'structure',
    icon: '📊',
    label: 'Table',
    fields: [
      { key: 'body', label: 'Rows (pipe-separated, first row is header)', type: 'textarea', spanFull: true, default: 'Mode | Best For | Speed\nInstant Editing | Quick chat capture & voice memos | Immediate\nText-Maker | Rich interactive MDX components | Visual' },
    ],
    build: (v) => `:::table\n${v.body}\n:::`,
  },
  // INTERACTIVE
  {
    id: 'accordion',
    cat: 'interactive',
    icon: '📂',
    label: 'Accordion',
    fields: [
      { key: 'title', label: 'Summary / Question', type: 'text', default: 'Click to expand details' },
      { key: 'body', label: 'Hidden Content', type: 'textarea', spanFull: true, default: 'Detailed explanation, notes, or nested Markdown go here.' },
    ],
    build: (v) => `<Accordion title="${v.title}">\n${v.body}\n</Accordion>`,
  },
  {
    id: 'tabs',
    cat: 'interactive',
    icon: '🗂️',
    label: 'Tabs',
    fields: [
      { key: 'tab1', label: 'Tab 1 Label', type: 'text', default: 'Overview' },
      { key: 'body1', label: 'Tab 1 Content', type: 'textarea', default: 'Content for the first tab.' },
      { key: 'tab2', label: 'Tab 2 Label', type: 'text', default: 'Details' },
      { key: 'body2', label: 'Tab 2 Content', type: 'textarea', default: 'Content for the second tab.' },
    ],
    build: (v) => `<Tabs>\n<Tab label="${v.tab1}">\n${v.body1}\n</Tab>\n<Tab label="${v.tab2}">\n${v.body2}\n</Tab>\n</Tabs>`,
  },
  {
    id: 'checklist',
    cat: 'interactive',
    icon: '☑️',
    label: 'Checklist',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Action Items' },
      { key: 'body', label: 'Items ([x] done, [ ] todo)', type: 'textarea', spanFull: true, default: '[x] Record voice memo\n[ ] Add MDX callout\n[ ] Publish updated .oru' },
    ],
    build: (v) => `<Checklist title="${v.title}">\n${v.body}\n</Checklist>`,
  },
  {
    id: 'spoiler',
    cat: 'interactive',
    icon: '🫣',
    label: 'Spoiler Box',
    fields: [
      { key: 'label', label: 'Prompt Label', type: 'text', default: 'Click to reveal answer' },
      { key: 'body', label: 'Hidden Content', type: 'textarea', spanFull: true, default: 'Hidden spoiler text goes here.' },
    ],
    build: (v) => `<Spoiler label="${v.label}">\n${v.body}\n</Spoiler>`,
  },
  {
    id: 'quiz',
    cat: 'interactive',
    icon: '✅',
    label: 'Quiz',
    fields: [
      { key: 'question', label: 'Question', type: 'text', spanFull: true, default: 'Which mode is best for rapid messenger-style capture?' },
      { key: 'correct', label: 'Correct Option Index (0-based)', type: 'text', default: '0' },
      { key: 'body', label: 'Options (- Option | Explanation)', type: 'textarea', spanFull: true, default: '- Instant Editing | Exactly! Press Enter to capture effortlessly.\n- Settings Panel | Settings are for book metadata.' },
    ],
    build: (v) => `<Quiz id="q-${Date.now().toString().slice(-4)}" question="${v.question}" correct="${v.correct || '0'}">\n${v.body}\n</Quiz>`,
  },
  // CODE & MEDIA
  {
    id: 'terminal',
    cat: 'code',
    icon: '🖥️',
    label: 'Terminal',
    fields: [
      { key: 'title', label: 'Window Title', type: 'text', default: 'bash' },
      { key: 'body', label: 'Commands / Output', type: 'textarea', spanFull: true, default: '$ oru-maker pack ./dist -o book.oru\n✓ Packed book.oru' },
    ],
    build: (v) => `<Terminal title="${v.title}">\n${v.body}\n</Terminal>`,
  },
  {
    id: 'code',
    cat: 'code',
    icon: '⌨️',
    label: 'Code Block',
    fields: [
      { key: 'lang', label: 'Language', type: 'text', default: 'rust' },
      { key: 'body', label: 'Code', type: 'textarea', spanFull: true, default: 'fn main() {\n    println!("Hello .oru!");\n}' },
    ],
    build: (v) => `\`\`\`${v.lang}\n${v.body}\n\`\`\``,
  },
  {
    id: 'wiki',
    cat: 'code',
    icon: '🔗',
    label: 'Wiki Link',
    fields: [
      { key: 'slug', label: 'Target Entry', type: 'entry-select', default: '' },
      { key: 'label', label: 'Display Label (optional)', type: 'text', default: '' },
    ],
    build: (v) => (v.label ? `[[${v.slug}|${v.label}]]` : `[[${v.slug}]]`),
    inline: true,
  },
  {
    id: 'embed',
    cat: 'code',
    icon: '▶️',
    label: 'Embed',
    fields: [
      { key: 'src', label: 'Embed URL (e.g. YouTube embed)', type: 'text', spanFull: true, default: 'https://www.youtube-nocookie.com/embed/VIDEO_ID' },
      { key: 'title', label: 'Caption', type: 'text', spanFull: true, default: 'Video Walkthrough' },
    ],
    build: (v) => `<Embed src="${v.src}" title="${v.title}" />`,
  },
  // INLINE POLISH
  {
    id: 'highlight',
    cat: 'inline',
    icon: '🖍️',
    label: 'Highlight',
    inline: true,
    fields: [
      { key: 'color', label: 'Color', type: 'select', options: ['yellow', 'green', 'blue', 'pink', 'purple'], default: 'yellow' },
      { key: 'body', label: 'Highlighted Text', type: 'text', spanFull: true, default: 'important phrase' },
    ],
    build: (v) => `<Highlight color="${v.color}">${v.body}</Highlight>`,
  },
  {
    id: 'badge',
    cat: 'inline',
    icon: '🏷️',
    label: 'Badge',
    inline: true,
    fields: [
      { key: 'tone', label: 'Tone', type: 'select', options: ['accent', 'success', 'warning', 'danger', 'muted'], default: 'accent' },
      { key: 'body', label: 'Badge Text', type: 'text', spanFull: true, default: 'NEW' },
    ],
    build: (v) => `<Badge tone="${v.tone}">${v.body}</Badge>`,
  },
  {
    id: 'kbd',
    cat: 'inline',
    icon: '⌨️',
    label: 'Kbd',
    inline: true,
    quickWrap: (sel) => `<Kbd>${sel}</Kbd>`,
    fields: [
      { key: 'body', label: 'Key Shortcut', type: 'text', spanFull: true, default: 'Ctrl+S' },
    ],
    build: (v) => `<Kbd>${v.body}</Kbd>`,
  },
  {
    id: 'inline-spoiler',
    cat: 'inline',
    icon: '🫣',
    label: 'Inline Spoiler',
    inline: true,
    quickWrap: (sel) => `<Spoiler>${sel}</Spoiler>`,
    fields: [
      { key: 'body', label: 'Hidden Text', type: 'text', spanFull: true, default: 'secret text' },
    ],
    build: (v) => `<Spoiler>${v.body}</Spoiler>`,
  },
];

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

function getActiveEntry() {
  return (state.book?.entries || []).find((e) => e.slug === state.entrySlug) || null;
}

function hasRichMarkers(body) {
  return /:::|<(Callout|QuoteFrame|Takeaway|KeyPoints|Steps|Timeline|ProsCons|Accordion|Tabs|Checklist|Terminal|Definition|Spoiler|Quiz|Stat|Progress|Embed|Highlight|Badge|Kbd)\b/.test(body || '');
}

function hydrateRichContent(root) {
  if (!root) return;
  root.querySelectorAll('.oru-spoiler').forEach((el) => {
    el.addEventListener('click', (ev) => {
      ev.stopPropagation();
      el.classList.toggle('revealed');
    });
  });
  root.querySelectorAll('.oru-tabs').forEach((tabs) => {
    const btns = Array.from(tabs.querySelectorAll(':scope > .oru-tab-bar > .oru-tab-btn'));
    const panels = Array.from(tabs.querySelectorAll(':scope > .oru-tab-panels > .oru-tab-panel'));
    btns.forEach((btn, idx) => {
      btn.addEventListener('click', (ev) => {
        ev.stopPropagation();
        btns.forEach((b, j) => b.classList.toggle('active', j === idx));
        panels.forEach((p, j) => { p.hidden = j !== idx; });
      });
    });
  });
  root.querySelectorAll('.oru-copy-btn').forEach((btn) => {
    btn.addEventListener('click', async (ev) => {
      ev.stopPropagation();
      try {
        await navigator.clipboard.writeText(btn.dataset.code || '');
        const t = btn.textContent;
        btn.textContent = '✓';
        setTimeout(() => { btn.textContent = t; }, 1100);
      } catch {}
    });
  });
  root.querySelectorAll('.oru-quiz').forEach((qroot) => {
    const correct = Number(qroot.dataset.correct);
    const fb = qroot.querySelector('.oru-quiz-fb');
    const btns = Array.from(qroot.querySelectorAll('.oru-quiz-opt'));
    btns.forEach((b, idx) => {
      b.addEventListener('click', (ev) => {
        ev.stopPropagation();
        btns.forEach((o, j) => {
          o.classList.remove('correct', 'wrong');
          if (j === idx) o.classList.add(j === correct ? 'correct' : 'wrong');
        });
        if (fb) fb.textContent = (idx === correct ? '✓ ' : '✗ ') + (b.dataset.exp || '');
      });
    });
  });
  root.querySelectorAll('.oru-accordion summary, .oru-check-item').forEach((el) => {
    el.addEventListener('click', (ev) => ev.stopPropagation());
  });
  root.querySelectorAll('a.wiki-link[data-wiki-slug]').forEach((a) => {
    a.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const slug = a.getAttribute('data-wiki-slug');
      if (slug) selectEntry(slug);
    });
  });
}

function showUndoToast(bookSlug, entrySnapshot, text = 'Message deleted') {
  if (state.undoDelete?.timer) clearTimeout(state.undoDelete.timer);
  const toast = document.getElementById('undoToast');
  document.getElementById('undoToastText').textContent = text;
  toast.hidden = false;
  const timer = setTimeout(() => {
    toast.hidden = true;
    state.undoDelete = null;
  }, 6000);
  state.undoDelete = { bookSlug, entrySnapshot, timer };
}

document.getElementById('undoToastBtn').addEventListener('click', async () => {
  if (!state.undoDelete) return;
  const { bookSlug, entrySnapshot, timer } = state.undoDelete;
  clearTimeout(timer);
  state.undoDelete = null;
  document.getElementById('undoToast').hidden = true;
  await api(`/api/books/${encodeURIComponent(bookSlug)}/entries`, {
    method: 'POST',
    body: JSON.stringify(entrySnapshot),
  });
  await loadBook(bookSlug, { preserveScroll: true });
});

async function loadBook(slug, opts = {}) {
  if (!slug) return;
  state.book = await api(`/api/books/${encodeURIComponent(slug)}`);
  renderEntriesList();
  populateForms();
  if (state.book.entries.length) {
    const nextEntry = state.entrySlug && state.book.entries.some((e) => e.slug === state.entrySlug)
      ? state.entrySlug
      : state.book.entries[0].slug;
    await selectEntry(nextEntry, opts);
  } else {
    state.entrySlug = null;
    state.tmMsgId = null;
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

async function selectEntry(slug, opts = {}) {
  if (state.tmDirty && state.tmMsgId && state.entrySlug && state.entrySlug !== slug) {
    await saveTextMakerMessage({ reload: false });
  }
  state.entrySlug = slug;
  state.inlineEditId = null;
  const entry = getActiveEntry();
  if (!entry) return;

  document.getElementById('chatEmpty').hidden = true;
  document.getElementById('chatActive').hidden = false;
  document.getElementById('activeEntryTitle').textContent = `${entry.icon} ${entry.title}`;
  document.getElementById('activeEntryMeta').textContent = `${entry.slug} · ${entry.locale} · ${(entry.tags || []).map((t) => '#' + t).join(' ')}`;
  document.getElementById('pinEntryBtn').textContent = entry.pinned ? '📌 Pinned' : '📌 Pin';

  renderEntriesList();
  await renderMessageStream(entry, opts);
  syncTextMakerWithEntry();
}

function applyEditMode(mode) {
  state.editMode = mode === 'textmaker' ? 'textmaker' : 'instant';
  localStorage.setItem('oru-studio-edit-mode', state.editMode);

  const ws = document.getElementById('chatWorkspace');
  const tmPane = document.getElementById('textMakerPane');
  const tmHint = document.getElementById('tmHintBanner');
  const composer = document.getElementById('composerForm');
  const isTm = state.editMode === 'textmaker';

  document.getElementById('instantModeBtn').classList.toggle('active', !isTm);
  document.getElementById('textMakerModeBtn').classList.toggle('active', isTm);
  ws.classList.toggle('textmaker-open', isTm);
  tmPane.hidden = !isTm;
  tmHint.hidden = !isTm;
  composer.hidden = isTm;

  if (isTm) {
    state.inlineEditId = null;
    syncTextMakerWithEntry();
  } else {
    closeTmBuilder();
  }
  highlightSelectedBubble();
}

function applyTmView(view) {
  state.tmView = ['split', 'write', 'preview'].includes(view) ? view : 'split';
  localStorage.setItem('oru-studio-tm-view', state.tmView);
  const split = document.getElementById('tmSplit');
  split.classList.remove('view-split', 'view-write', 'view-preview');
  split.classList.add(`view-${state.tmView}`);
  document.querySelectorAll('[data-tm-view]').forEach((b) => {
    b.classList.toggle('active', b.dataset.tmView === state.tmView);
  });
}

function highlightSelectedBubble() {
  document.querySelectorAll('#messageStream .bubble').forEach((el) => {
    el.classList.toggle('tm-selected', state.editMode === 'textmaker' && el.dataset.msgId === state.tmMsgId);
  });
}

async function openMessageInTextMaker(msgId) {
  if (state.tmDirty && state.tmMsgId && state.tmMsgId !== msgId) {
    await saveTextMakerMessage({ reload: false });
  }
  state.tmMsgId = msgId;
  if (state.editMode !== 'textmaker') {
    applyEditMode('textmaker');
  } else {
    syncTextMakerWithEntry();
    highlightSelectedBubble();
  }
}

function syncTextMakerWithEntry() {
  if (state.editMode !== 'textmaker') return;
  const entry = getActiveEntry();
  const msgs = entry?.messages || [];
  if (!msgs.length) {
    state.tmMsgId = null;
    state.tmDirty = false;
    document.getElementById('tmEmpty').hidden = false;
    document.getElementById('tmBody').hidden = true;
    document.getElementById('tmMsgBadge').textContent = 'No messages yet';
    document.getElementById('tmDirtyDot').hidden = true;
    return;
  }

  let idx = msgs.findIndex((m) => m.id === state.tmMsgId);
  if (idx < 0) {
    idx = msgs.length - 1;
    state.tmMsgId = msgs[idx].id;
  }
  const msg = msgs[idx];
  document.getElementById('tmEmpty').hidden = true;
  document.getElementById('tmBody').hidden = false;
  document.getElementById('tmMsgBadge').textContent = `#${idx + 1} of ${msgs.length} · ${msg.kind}`;
  document.getElementById('tmPrevBtn').disabled = idx <= 0;
  document.getElementById('tmNextBtn').disabled = idx >= msgs.length - 1;

  const editor = document.getElementById('tmEditor');
  editor.value = msg.body || '';
  state.tmDirty = false;
  document.getElementById('tmDirtyDot').hidden = true;
  highlightSelectedBubble();
  refreshTmLivePreview();
}

async function refreshTmLivePreview() {
  if (!state.book) return;
  const body = document.getElementById('tmEditor').value;
  const preview = document.getElementById('tmPreview');
  if (!body.trim()) {
    preview.innerHTML = '<p class="muted">Live preview will appear here as you write or insert MDX components...</p>';
    return;
  }
  try {
    const res = await api(`/api/books/${encodeURIComponent(state.book.meta.slug)}/render-preview`, {
      method: 'POST',
      body: JSON.stringify({ body }),
    });
    preview.innerHTML = res.html || '';
    hydrateRichContent(preview);
  } catch {
    preview.textContent = body;
  }
}

function scheduleTmPreview() {
  clearTimeout(state.tmPreviewTimer);
  state.tmPreviewTimer = setTimeout(refreshTmLivePreview, 140);
}

async function saveTextMakerMessage({ reload = true } = {}) {
  if (!state.book || !state.entrySlug || !state.tmMsgId) return;
  const body = document.getElementById('tmEditor').value;
  const bookSlug = state.book.meta.slug;
  await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(state.entrySlug)}/messages/${encodeURIComponent(state.tmMsgId)}`, {
    method: 'PUT',
    body: JSON.stringify({ body }),
  });
  state.tmDirty = false;
  document.getElementById('tmDirtyDot').hidden = true;
  const saveBtn = document.getElementById('tmSaveBtn');
  const prev = saveBtn.textContent;
  saveBtn.textContent = '✓ Saved';
  setTimeout(() => { saveBtn.textContent = prev; }, 1000);
  if (reload) {
    await loadBook(bookSlug, { preserveScroll: true });
  }
}

async function createAndEditNewTmMessage() {
  if (!state.book || !state.entrySlug) return;
  if (state.tmDirty && state.tmMsgId) {
    await saveTextMakerMessage({ reload: false });
  }
  const bookSlug = state.book.meta.slug;
  const updatedEntry = await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(state.entrySlug)}/messages`, {
    method: 'POST',
    body: JSON.stringify({ kind: 'text', body: '' }),
  });
  const newest = updatedEntry.messages?.[updatedEntry.messages.length - 1];
  if (newest) state.tmMsgId = newest.id;
  await loadBook(bookSlug);
  document.getElementById('tmEditor')?.focus();
}

function renderTmPalette() {
  const grid = document.getElementById('tmCompGrid');
  if (!grid) return;
  const items = TM_COMPONENTS.filter((c) => state.tmCategory === 'all' || c.cat === state.tmCategory);
  grid.innerHTML = '';
  for (const comp of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tm-comp-btn ${state.tmActiveBuilder?.id === comp.id ? 'active' : ''}`;
    btn.innerHTML = `<span>${comp.icon}</span><span>${escapeHtml(comp.label)}</span>`;
    btn.addEventListener('click', () => handleTmComponentPick(comp));
    grid.appendChild(btn);
  }
}

function insertIntoTmEditor(snippet, isInline = false) {
  const ed = document.getElementById('tmEditor');
  const start = state.tmSelStart ?? ed.selectionStart ?? ed.value.length;
  const end = state.tmSelEnd ?? ed.selectionEnd ?? start;
  const before = ed.value.slice(0, start);
  const after = ed.value.slice(end);
  const padBefore = !isInline && before.length > 0 && !before.endsWith('\n\n')
    ? (before.endsWith('\n') ? '\n' : '\n\n')
    : '';
  const padAfter = !isInline && after.length > 0 && !after.startsWith('\n') ? '\n\n' : (!isInline ? '\n' : '');
  const full = `${padBefore}${snippet}${padAfter}`;
  ed.value = before + full + after;
  const caret = before.length + full.length;
  ed.focus();
  ed.setSelectionRange(caret, caret);
  state.tmSelStart = caret;
  state.tmSelEnd = caret;
  state.tmDirty = true;
  document.getElementById('tmDirtyDot').hidden = false;
  refreshTmLivePreview();
}

function handleTmComponentPick(comp) {
  const ed = document.getElementById('tmEditor');
  state.tmSelStart = ed.selectionStart ?? ed.value.length;
  state.tmSelEnd = ed.selectionEnd ?? state.tmSelStart;
  const selected = ed.value.slice(state.tmSelStart, state.tmSelEnd);

  // One-click instant wrap when text is selected for quick inline components
  if (selected.trim() && comp.quickWrap) {
    insertIntoTmEditor(comp.quickWrap(selected), true);
    closeTmBuilder();
    return;
  }

  openTmBuilder(comp, selected);
}

function openTmBuilder(comp, selectedText = '') {
  state.tmActiveBuilder = comp;
  renderTmPalette();
  const form = document.getElementById('tmBuilder');
  const fieldsEl = document.getElementById('tmBuilderFields');
  document.getElementById('tmBuilderTitle').textContent = `${comp.icon} Insert ${comp.label}`;
  fieldsEl.innerHTML = '';

  for (const f of comp.fields) {
    const label = document.createElement('label');
    if (f.spanFull) label.className = 'span-full';
    const titleSpan = document.createElement('span');
    titleSpan.textContent = f.label;
    label.appendChild(titleSpan);

    let ctrl;
    if (f.type === 'select') {
      ctrl = document.createElement('select');
      ctrl.innerHTML = f.options.map((o) => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join('');
      ctrl.value = f.default || f.options[0];
    } else if (f.type === 'entry-select') {
      ctrl = document.createElement('select');
      const entries = state.book?.entries || [];
      ctrl.innerHTML = entries.map((e) => `<option value="${escapeHtml(e.slug)}">${escapeHtml(e.icon)} ${escapeHtml(e.title)} (${escapeHtml(e.slug)})</option>`).join('');
      const other = entries.find((e) => e.slug !== state.entrySlug) || entries[0];
      if (other) ctrl.value = other.slug;
    } else if (f.type === 'textarea') {
      ctrl = document.createElement('textarea');
      ctrl.rows = 3;
      ctrl.value = (f.key === 'body' && selectedText.trim()) ? selectedText : (f.default || '');
    } else {
      ctrl = document.createElement('input');
      ctrl.type = 'text';
      ctrl.value = ((f.key === 'body' || f.key === 'label') && selectedText.trim()) ? selectedText : (f.default || '');
    }
    ctrl.dataset.fieldKey = f.key;
    label.appendChild(ctrl);
    fieldsEl.appendChild(label);
  }

  form.hidden = false;
  fieldsEl.querySelector('input, textarea, select')?.focus();
}

function closeTmBuilder() {
  state.tmActiveBuilder = null;
  document.getElementById('tmBuilder').hidden = true;
  renderTmPalette();
}

async function renderMessageStream(entry, opts = {}) {
  const stream = document.getElementById('messageStream');
  const prevScroll = stream.scrollTop;
  const bookSlug = state.book.meta.slug;
  const msgs = entry.messages || [];

  // Batch render all message bodies via the exact Rust MDX renderer for 100% parity
  let renderedMap = {};
  if (msgs.length) {
    try {
      const res = await api(`/api/books/${encodeURIComponent(bookSlug)}/render-preview`, {
        method: 'POST',
        body: JSON.stringify({ items: msgs.map((m) => ({ id: m.id, body: m.body || '' })) }),
      });
      renderedMap = res.items || {};
    } catch {
      renderedMap = {};
    }
  }

  stream.innerHTML = '';

  for (const msg of msgs) {
    const el = document.createElement('article');
    el.className = 'bubble';
    el.dataset.msgId = msg.id;
    if (state.editMode === 'textmaker' && state.tmMsgId === msg.id) {
      el.classList.add('tm-selected');
    }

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

    const bodyHtml = renderedMap[msg.id]
      ? renderedMap[msg.id]
      : (msg.body ? `<p>${escapeHtml(msg.body)}</p>` : '<p class="muted">(empty message)</p>');

    el.innerHTML = `
      ${mediaHtml}
      <div class="bubble-body rich-content">${bodyHtml}</div>
      <div class="bubble-foot">
        <span>${escapeHtml(msg.created_at)} · ${escapeHtml(msg.kind)}</span>
        <div class="bubble-actions">
          <button type="button" class="tiny-btn edit-msg" title="Quick inline edit">✎ Edit</button>
          <button type="button" class="tiny-btn accent-text tm-msg" title="Style with rich MDX components in Text-Maker">✨ Text-Maker</button>
          <button type="button" class="tiny-btn danger del-msg" title="Instant delete (with Undo)">🗑</button>
        </div>
      </div>
    `;

    hydrateRichContent(el.querySelector('.bubble-body'));

    // In Text-Maker mode, clicking anywhere on a bubble selects it into Text-Maker Studio!
    el.addEventListener('click', (ev) => {
      if (ev.target.closest('button, a, audio, video, textarea, input, summary')) return;
      if (state.editMode === 'textmaker') {
        openMessageInTextMaker(msg.id);
      }
    });

    // In Instant mode, double-clicking a bubble starts fast inline editing
    el.querySelector('.bubble-body').addEventListener('dblclick', () => {
      if (state.editMode === 'instant') {
        startInlineEdit(el, entry, msg);
      }
    });

    el.querySelector('.edit-msg').addEventListener('click', (ev) => {
      ev.stopPropagation();
      startInlineEdit(el, entry, msg);
    });

    el.querySelector('.tm-msg').addEventListener('click', (ev) => {
      ev.stopPropagation();
      openMessageInTextMaker(msg.id);
    });

    el.querySelector('.del-msg').addEventListener('click', async (ev) => {
      ev.stopPropagation();
      const entrySnapshot = structuredClone(entry);
      if (state.tmMsgId === msg.id) state.tmMsgId = null;
      await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`, {
        method: 'DELETE',
      });
      showUndoToast(bookSlug, entrySnapshot, 'Message deleted');
      await loadBook(bookSlug, { preserveScroll: true });
    });

    stream.appendChild(el);
  }

  stream.scrollTop = opts.preserveScroll ? prevScroll : stream.scrollHeight;
}

function startInlineEdit(bubbleEl, entry, msg) {
  const bookSlug = state.book.meta.slug;
  const bodyEl = bubbleEl.querySelector('.bubble-body');
  if (!bodyEl || bubbleEl.dataset.editing === '1') return;
  bubbleEl.dataset.editing = '1';
  state.inlineEditId = msg.id;

  const wrap = document.createElement('div');
  wrap.className = 'inline-edit-wrap';
  wrap.innerHTML = `
    <textarea rows="3"></textarea>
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
    const updated = ta.value;
    state.inlineEditId = null;
    await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`, {
      method: 'PUT',
      body: JSON.stringify({ body: updated }),
    });
    await loadBook(bookSlug, { preserveScroll: true });
  };

  const cancel = () => {
    state.inlineEditId = null;
    renderMessageStream(getActiveEntry() || entry, { preserveScroll: true });
  };

  wrap.querySelector('.save-inline').addEventListener('click', commit);
  wrap.querySelector('.cancel-inline').addEventListener('click', cancel);
  wrap.querySelector('.promote-tm').addEventListener('click', async () => {
    if (ta.value !== (msg.body || '')) {
      await api(`/api/books/${encodeURIComponent(bookSlug)}/entries/${encodeURIComponent(entry.slug)}/messages/${encodeURIComponent(msg.id)}`, {
        method: 'PUT',
        body: JSON.stringify({ body: ta.value }),
      });
      await loadBook(bookSlug, { preserveScroll: true });
    }
    await openMessageInTextMaker(msg.id);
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

function setPendingAttachment(att) {
  state.pendingMedia = att;
  const bar = document.getElementById('pendingAttachment');
  if (!att) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  document.getElementById('pendingLabel').textContent = `Ready to send (${att.kind}): ${att.media_name} — add a caption below and press Enter!`;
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

// Instant Mode Composer: Enter sends immediately (Shift+Enter inserts newline), Paste attaches images
document.getElementById('composerForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  if (!state.book || !state.entrySlug) return;
  const input = document.getElementById('composerInput');
  const body = input.value.trim();
  const att = state.pendingMedia;
  if (!body && !att) return;

  const kind = att ? att.kind : (hasRichMarkers(body) ? 'component' : 'text');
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
  input.focus();
});

document.getElementById('composerInput').addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    document.getElementById('composerForm').requestSubmit();
  }
});

document.getElementById('composerInput').addEventListener('paste', async (e) => {
  const items = e.clipboardData?.items;
  if (!items || !state.book) return;
  for (const item of items) {
    if (item.kind === 'file' && item.type.startsWith('image/')) {
      const file = item.getAsFile();
      if (file) {
        const ext = (file.type.split('/')[1] || 'png').replace('jpeg', 'jpg');
        const ts = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
        await uploadMediaBlob(`paste-${ts}.${ext}`, file, 'image');
        break;
      }
    }
  }
});

// Two-mode & Text-Maker Studio Controls
document.querySelectorAll('[data-edit-mode]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    if (btn.dataset.editMode === 'instant' && state.tmDirty && state.tmMsgId) {
      await saveTextMakerMessage({ reload: true });
    }
    applyEditMode(btn.dataset.editMode);
  });
});

document.getElementById('tmCloseBtn').addEventListener('click', async () => {
  if (state.tmDirty && state.tmMsgId) {
    await saveTextMakerMessage({ reload: true });
  }
  applyEditMode('instant');
});

document.getElementById('tmSaveBtn').addEventListener('click', () => saveTextMakerMessage({ reload: true }));
document.getElementById('tmNewMsgBtn').addEventListener('click', createAndEditNewTmMessage);
document.getElementById('tmEmptyNewBtn').addEventListener('click', createAndEditNewTmMessage);

document.getElementById('tmPrevBtn').addEventListener('click', () => {
  const msgs = getActiveEntry()?.messages || [];
  const idx = msgs.findIndex((m) => m.id === state.tmMsgId);
  if (idx > 0) openMessageInTextMaker(msgs[idx - 1].id);
});

document.getElementById('tmNextBtn').addEventListener('click', () => {
  const msgs = getActiveEntry()?.messages || [];
  const idx = msgs.findIndex((m) => m.id === state.tmMsgId);
  if (idx >= 0 && idx < msgs.length - 1) openMessageInTextMaker(msgs[idx + 1].id);
});

document.querySelectorAll('[data-tm-view]').forEach((btn) => {
  btn.addEventListener('click', () => applyTmView(btn.dataset.tmView));
});

document.querySelectorAll('#tmCatBar .cat-pill').forEach((pill) => {
  pill.addEventListener('click', () => {
    state.tmCategory = pill.dataset.cat;
    document.querySelectorAll('#tmCatBar .cat-pill').forEach((p) => p.classList.toggle('active', p === pill));
    renderTmPalette();
  });
});

document.getElementById('tmBuilderCancel').addEventListener('click', closeTmBuilder);
document.getElementById('tmBuilderCancel2').addEventListener('click', closeTmBuilder);

document.getElementById('tmBuilder').addEventListener('submit', (e) => {
  e.preventDefault();
  if (!state.tmActiveBuilder) return;
  const vals = {};
  document.querySelectorAll('#tmBuilderFields [data-field-key]').forEach((el) => {
    vals[el.dataset.fieldKey] = el.value.trim();
  });
  const snippet = state.tmActiveBuilder.build(vals);
  insertIntoTmEditor(snippet, Boolean(state.tmActiveBuilder.inline));
  closeTmBuilder();
});

document.getElementById('tmEditor').addEventListener('input', () => {
  state.tmDirty = true;
  document.getElementById('tmDirtyDot').hidden = false;
  scheduleTmPreview();
});

document.getElementById('tmEditor').addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
    e.preventDefault();
    saveTextMakerMessage({ reload: true });
  } else if (e.key === 'Tab') {
    e.preventDefault();
    const ed = e.target;
    const s = ed.selectionStart;
    const end = ed.selectionEnd;
    ed.value = ed.value.slice(0, s) + '  ' + ed.value.slice(end);
    ed.setSelectionRange(s + 2, s + 2);
    state.tmDirty = true;
    document.getElementById('tmDirtyDot').hidden = false;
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
  document.getElementById('setLocale').value = m.default_locale || 'en';
  document.getElementById('setOrigins').value = (m.allowed_origins || []).join(', ');

  const p = m.publish || {};
  document.getElementById('pubBaseUrl').value = p.public_base_url || '';
  document.getElementById('pubTransport').value = p.transport || 'none';
  document.getElementById('pubRcloneRemote').value = p.rclone_remote || '';
  document.getElementById('pubLocalDir').value = p.local_target_dir || '';
  document.getElementById('pubDeltaSync').checked = p.delta_sync !== false;
  document.getElementById('pubUploadFullOru').checked = p.upload_full_oru !== false;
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
      delta_sync: document.getElementById('pubDeltaSync').checked,
      upload_full_oru: document.getElementById('pubUploadFullOru').checked,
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
renderTmPalette();
applyTmView(state.tmView);
applyEditMode(state.editMode);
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
