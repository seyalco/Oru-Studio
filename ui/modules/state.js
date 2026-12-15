// Centralized reactive application state, MDX component catalog, and Slash commands.

export const TOPIC_COLORS = [
  '#6366f1',
  '#8b5cf6',
  '#ec4899',
  '#f43f5e',
  '#f59e0b',
  '#10b981',
  '#06b6d4',
  '#3b82f6',
];

export const SLASH_COMMANDS = [
  { cmd: '/callout', icon: '💡', label: 'Callout Box', snippet: '<Callout type="tip" title="Note">\nWrite your highlighted note here.\n</Callout>' },
  { cmd: '/todo', icon: '☑️', label: 'Interactive Checklist', snippet: '<Checklist title="Tasks">\n[ ] First item\n[ ] Second item\n</Checklist>' },
  { cmd: '/quote', icon: '❝', label: 'Quote Frame', snippet: '<QuoteFrame variant="glow" author="Source">\nMemorable quote here.\n</QuoteFrame>' },
  { cmd: '/code', icon: '⌨️', label: 'Code Block', snippet: '```bash\n\n```' },
  { cmd: '/steps', icon: '🔢', label: 'Step-by-Step', snippet: '<Steps title="Steps">\nStep 1 | Description\nStep 2 | Description\n</Steps>' },
  { cmd: '/table', icon: '📊', label: 'Table', snippet: ':::table\nColumn A | Column B\nValue 1 | Value 2\n:::' },
  { cmd: '/spoiler', icon: '🫣', label: 'Spoiler Box', snippet: '<Spoiler label="Click to reveal">\nHidden details\n</Spoiler>' },
  { cmd: '/date', icon: '📅', label: 'Insert Today Date', snippet: () => `**${new Date().toISOString().slice(0, 10)}** — ` },
  { cmd: '/schedule', icon: '🕒', label: 'Schedule / Backdate This Note', action: 'schedule' },
  { cmd: '/backdate', icon: '🕰️', label: 'Log This Note to a Past Date', action: 'schedule' },
  { cmd: '/voice', icon: '🎙️', label: 'Start Voice Memo', action: 'record-voice' },
];

export const TM_COMPONENTS = [
  {
    id: 'callout',
    cat: 'cards',
    icon: '💡',
    label: 'Callout',
    fields: [
      { key: 'type', label: 'Style', type: 'select', options: ['tip', 'note', 'warning', 'important', 'success'], default: 'tip' },
      { key: 'title', label: 'Title', type: 'text', default: 'Key Note' },
      { key: 'body', label: 'Content', type: 'textarea', spanFull: true, default: 'Write your highlighted insight here.' },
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
      { key: 'body', label: 'Definition', type: 'textarea', spanFull: true, default: 'Clear, concise explanation.' },
    ],
    build: (v) => `<Definition term="${v.term}">\n${v.body}\n</Definition>`,
  },
  {
    id: 'stat',
    cat: 'cards',
    icon: '📊',
    label: 'Stat',
    fields: [
      { key: 'value', label: 'Value', type: 'text', default: '100%' },
      { key: 'label', label: 'Label', type: 'text', default: 'Offline Ready' },
      { key: 'note', label: 'Footnote', type: 'text', default: 'Local-first .oru' },
    ],
    build: (v) => `<Stat value="${v.value}" label="${v.label}" note="${v.note}" />`,
  },
  {
    id: 'progress',
    cat: 'cards',
    icon: '📈',
    label: 'Progress',
    fields: [
      { key: 'label', label: 'Label', type: 'text', default: 'Milestone Progress' },
      { key: 'value', label: 'Current', type: 'text', default: '75' },
      { key: 'max', label: 'Max', type: 'text', default: '100' },
    ],
    build: (v) => `<Progress label="${v.label}" value="${v.value}" max="${v.max}" />`,
  },
  {
    id: 'steps',
    cat: 'structure',
    icon: '🔢',
    label: 'Steps',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Step-by-Step Guide' },
      { key: 'body', label: 'Steps (Title | Description)', type: 'textarea', spanFull: true, default: 'Capture quickly | Drop notes or voice memos in Instant mode\nPolish visually | Click any note in Text-Maker to add MDX\nPublish .oru | Sync across devices with one click' },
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
      { key: 'body', label: 'Bullet Items', type: 'textarea', spanFull: true, default: '- First key insight\n- Second key insight\n- Third key insight' },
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
      { key: 'body', label: '+ Pro / - Con lines', type: 'textarea', spanFull: true, default: '+ Fast offline access\n+ Single portable archive\n- Initial setup required' },
    ],
    build: (v) => `<ProsCons title="${v.title}">\n${v.body}\n</ProsCons>`,
  },
  {
    id: 'timeline',
    cat: 'structure',
    icon: '⏳',
    label: 'Timeline',
    fields: [
      { key: 'title', label: 'Title', type: 'text', default: 'Timeline' },
      { key: 'body', label: 'Events (Date | Heading | Detail)', type: 'textarea', spanFull: true, default: 'Day 1 | Kickoff | Recorded initial voice memo\nDay 3 | Release | Published .oru v1' },
    ],
    build: (v) => `<Timeline title="${v.title}">\n${v.body}\n</Timeline>`,
  },
  {
    id: 'table',
    cat: 'structure',
    icon: '📊',
    label: 'Table',
    fields: [
      { key: 'body', label: 'Rows (pipe-separated, first row header)', type: 'textarea', spanFull: true, default: 'Feature | Instant | Text-Maker\nSpeed | Messenger-fast | Visual MDX Studio' },
    ],
    build: (v) => `:::table\n${v.body}\n:::`,
  },
  {
    id: 'accordion',
    cat: 'interactive',
    icon: '📂',
    label: 'Accordion',
    fields: [
      { key: 'title', label: 'Summary / Question', type: 'text', default: 'Click to expand details' },
      { key: 'body', label: 'Hidden Content', type: 'textarea', spanFull: true, default: 'Detailed notes go here.' },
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
      { key: 'body1', label: 'Tab 1 Content', type: 'textarea', default: 'First tab content.' },
      { key: 'tab2', label: 'Tab 2 Label', type: 'text', default: 'Details' },
      { key: 'body2', label: 'Tab 2 Content', type: 'textarea', default: 'Second tab content.' },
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
      { key: 'body', label: '[x] done / [ ] todo', type: 'textarea', spanFull: true, default: '[x] Record voice memo\n[ ] Polish with Text-Maker\n[ ] Sync .oru' },
    ],
    build: (v) => `<Checklist title="${v.title}">\n${v.body}\n</Checklist>`,
  },
  {
    id: 'spoiler',
    cat: 'interactive',
    icon: '🫣',
    label: 'Spoiler Box',
    fields: [
      { key: 'label', label: 'Prompt Label', type: 'text', default: 'Click to reveal' },
      { key: 'body', label: 'Hidden Content', type: 'textarea', spanFull: true, default: 'Hidden spoiler text.' },
    ],
    build: (v) => `<Spoiler label="${v.label}">\n${v.body}\n</Spoiler>`,
  },
  {
    id: 'quiz',
    cat: 'interactive',
    icon: '✅',
    label: 'Quiz',
    fields: [
      { key: 'question', label: 'Question', type: 'text', spanFull: true, default: 'Which mode is fastest for quick capture?' },
      { key: 'correct', label: 'Correct Index (0-based)', type: 'text', default: '0' },
      { key: 'body', label: 'Options (- Option | Explanation)', type: 'textarea', spanFull: true, default: '- Instant Editing | Exactly! Zero-friction capture.\n- Settings | Settings is for configuration.' },
    ],
    build: (v) => `<Quiz id="q-${Date.now().toString().slice(-4)}" question="${v.question}" correct="${v.correct || '0'}">\n${v.body}\n</Quiz>`,
  },
  {
    id: 'terminal',
    cat: 'code',
    icon: '🖥️',
    label: 'Terminal',
    fields: [
      { key: 'title', label: 'Window Title', type: 'text', default: 'bash' },
      { key: 'body', label: 'Commands / Output', type: 'textarea', spanFull: true, default: '$ oru-maker pack ./dist -o book.oru\n✓ Packed cleanly' },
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
    inline: true,
    fields: [
      { key: 'slug', label: 'Target Topic', type: 'entry-select', default: '' },
      { key: 'label', label: 'Display Label (optional)', type: 'text', default: '' },
    ],
    build: (v) => (v.label ? `[[${v.slug}|${v.label}]]` : `[[${v.slug}]]`),
  },
  {
    id: 'embed',
    cat: 'code',
    icon: '▶️',
    label: 'Embed',
    fields: [
      { key: 'src', label: 'Embed URL (e.g. YouTube)', type: 'text', spanFull: true, default: 'https://www.youtube-nocookie.com/embed/VIDEO_ID' },
      { key: 'title', label: 'Caption', type: 'text', spanFull: true, default: 'Video Walkthrough' },
    ],
    build: (v) => `<Embed src="${v.src}" title="${v.title}" />`,
  },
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
    fields: [{ key: 'body', label: 'Key Shortcut', type: 'text', spanFull: true, default: 'Ctrl+K' }],
    build: (v) => `<Kbd>${v.body}</Kbd>`,
  },
  {
    id: 'inline-spoiler',
    cat: 'inline',
    icon: '🫣',
    label: 'Inline Spoiler',
    inline: true,
    quickWrap: (sel) => `<Spoiler>${sel}</Spoiler>`,
    fields: [{ key: 'body', label: 'Hidden Text', type: 'text', spanFull: true, default: 'secret text' }],
    build: (v) => `<Spoiler>${v.body}</Spoiler>`,
  },
];

export const state = {
  lang: localStorage.getItem('oru-studio-lang') || 'en',
  theme: localStorage.getItem('oru-studio-theme') || 'dark',
  sendShortcut: localStorage.getItem('oru-studio-send-shortcut') || 'enter', // 'enter' | 'ctrl-enter'
  editMode: localStorage.getItem('oru-studio-edit-mode') || 'instant', // 'instant' | 'textmaker'
  activeMode: 'notebook',
  books: [],
  book: null,
  activeEntryData: null,
  topicCache: new Map(), // LRU: slug -> { data, scrollTop, updatedAt }
  journalItems: null,
  mediaVaultState: { filter: 'all', total: 0, items: [] },
  backlinks: {},
  entrySlug: null,
  activeFolder: 'All', // 'All' | 'Pinned' | folder name
  topicSort: (() => {
    const saved = localStorage.getItem('oru-studio-topic-sort');
    return saved === 'alpha' ? 'alpha' : 'recent';
  })(),
  topicHierarchy: localStorage.getItem('oru-studio-topic-hierarchy') || 'nested', // 'nested' | 'flat'
  sidebarScopeSlug: null, // Active parent topic drilled into in the sidebar (Telegram forum-group style)
  collapsedFolders: new Set(
    (() => {
      try {
        const raw = JSON.parse(localStorage.getItem('oru-studio-collapsed-folders') || '[]');
        return Array.isArray(raw) ? raw : [];
      } catch {
        return [];
      }
    })()
  ),
  collapsedParents: new Set(
    (() => {
      try {
        const raw = JSON.parse(localStorage.getItem('oru-studio-collapsed-parents') || '[]');
        return Array.isArray(raw) ? raw : [];
      } catch {
        return [];
      }
    })()
  ),
  showArchived: false,
  // Composer staging
  stagedAttachments: [], // [{ kind, media_url, media_name, size_bytes, duration_ms }]
  stagedTimestamp: null, // ISO-8601 UTC chosen in the schedule modal (past = backdate, future = queue)
  replyToMsgId: null,
  // Voice recorder
  mediaRecorder: null,
  recStream: null,
  recAudioCtx: null,
  recAnalyser: null,
  recAnimFrame: null,
  recChunks: [],
  recTimer: null,
  recSeconds: 0,
  recPaused: false,
  recDiscarded: false,
  // Pinned message cycling
  pinnedCycleIdx: 0,
  // Right drawers
  inspectorOpen: localStorage.getItem('oru-studio-inspector') === '1',
  inspectorTab: 'overview',
  // Text-Maker state
  tmMsgId: null,
  tmDirty: false,
  tmView: localStorage.getItem('oru-studio-tm-view') || 'split',
  tmCategory: 'all',
  tmActiveBuilder: null,
  tmPreviewTimer: null,
  tmSelStart: 0,
  tmSelEnd: 0,
  // Journal calendar
  calYear: new Date().getFullYear(),
  calMonth: new Date().getMonth(),
  // Local calendar day (never `toISOString()`, which is UTC and would push
  // late-night notes onto the previous day).
  selectedJournalDay: (() => {
    const d = new Date();
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
  })(),
  journalFilter: 'day', // 'day' | 'upcoming'
  // Media vault filter & pagination
  mediaFilter: 'all',
  mediaVisibleCount: 60,
  // Windowed topic stream pagination (keeps 1,000+ note topics instant)
  streamVisibleCount: 60,
  // Move message modal target
  moveMsgId: null,
  // Viewer manifest & active target ({ kind: 'authored', slug } | { kind: 'received', id })
  viewerManifest: null,
  viewerTarget: null,
  // Author release status & Recipient read-only subscriptions
  releaseInfo: null,
  subscriptions: [],
};

export function getActiveEntry() {
  if (state.activeEntryData && state.activeEntryData.slug === state.entrySlug) {
    return state.activeEntryData;
  }
  return (state.book?.entries || []).find((e) => e.slug === state.entrySlug) || null;
}

export function cacheTopicPut(slug, data, scrollTop = null) {
  if (!slug || !data) return;
  if (state.topicCache.has(slug)) state.topicCache.delete(slug);
  state.topicCache.set(slug, {
    data,
    scrollTop,
    updatedAt: data.updated_at || '',
  });
  // Bound client LRU cache to 12 most recently viewed topics.
  while (state.topicCache.size > 12) {
    const oldest = state.topicCache.keys().next().value;
    state.topicCache.delete(oldest);
  }
}

export function invalidateTopicCache(slug = null) {
  if (slug) state.topicCache.delete(slug);
  else state.topicCache.clear();
  state.journalItems = null;
}

export function isFolderCollapsed(bookSlug, folderKey) {
  return state.collapsedFolders.has(`${bookSlug}::${folderKey}`);
}

export function toggleFolderCollapsed(bookSlug, folderKey) {
  const key = `${bookSlug}::${folderKey}`;
  if (state.collapsedFolders.has(key)) state.collapsedFolders.delete(key);
  else state.collapsedFolders.add(key);
  try {
    localStorage.setItem('oru-studio-collapsed-folders', JSON.stringify([...state.collapsedFolders]));
  } catch {}
}

export function isParentCollapsed(bookSlug, entrySlug) {
  return state.collapsedParents.has(`${bookSlug}::${entrySlug}`);
}

export function toggleParentCollapsed(bookSlug, entrySlug) {
  const key = `${bookSlug}::${entrySlug}`;
  if (state.collapsedParents.has(key)) state.collapsedParents.delete(key);
  else state.collapsedParents.add(key);
  try {
    localStorage.setItem('oru-studio-collapsed-parents', JSON.stringify([...state.collapsedParents]));
  } catch {}
}
