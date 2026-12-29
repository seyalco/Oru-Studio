// Shared API transport, formatting helpers, toast/confirm utilities, and interactive MDX hydration.

export async function api(url, opts = {}) {
  const res = await fetch(url, {
    headers: { 'Content-Type': 'application/json', ...(opts.headers || {}) },
    ...opts,
  });
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!res.ok) throw new Error(data?.error || data || `HTTP ${res.status}`);
  return data;
}

export function escapeHtml(s) {
  return String(s || '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;');
}

export function arrayBufferToBase64(buf) {
  const bytes = new Uint8Array(buf);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(bin);
}

export function formatBytes(bytes) {
  const n = Number(bytes || 0);
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}

export function formatDuration(seconds) {
  const s = Math.max(0, Math.round(Number(seconds || 0)));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${String(rem).padStart(2, '0')}`;
}

export function formatRelativeTime(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  const now = new Date();
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) {
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  }
  const diffDays = Math.floor((now - d) / 86400000);
  if (diffDays === 1) return 'Yesterday';
  if (diffDays < 7) return d.toLocaleDateString([], { weekday: 'short' });
  return d.toLocaleDateString([], { month: 'short', day: 'numeric' });
}

/**
 * Calendar day key (`YYYY-MM-DD`) in the viewer's LOCAL timezone.
 *
 * Never use `toISOString().slice(0, 10)` for grouping: that is UTC, so a note
 * written at 23:30 local would land on the wrong day.
 */
export function localDayKey(value) {
  if (!value) return '';
  const d = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(d.getTime())) return String(value).slice(0, 10);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

/** Parses a `YYYY-MM-DD` key as LOCAL noon so the date can never shift a day. */
function dayKeyToDate(isoDate) {
  const parts = String(isoDate).split('-').map(Number);
  if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) {
    return new Date(`${isoDate}T12:00:00Z`);
  }
  return new Date(parts[0], parts[1] - 1, parts[2], 12, 0, 0);
}

export function formatDateHeading(isoDate) {
  if (!isoDate) return '';
  const d = dayKeyToDate(isoDate);
  if (Number.isNaN(d.getTime())) return isoDate;
  const todayStr = localDayKey(new Date());
  const yest = new Date();
  yest.setDate(yest.getDate() - 1);
  if (isoDate === todayStr) return 'Today';
  if (isoDate === localDayKey(yest)) return 'Yesterday';
  return d.toLocaleDateString([], { year: 'numeric', month: 'long', day: 'numeric' });
}

/** `true` while a note is still waiting for its `scheduled_for` moment. */
export function isUpcoming(msg, nowMs = Date.now()) {
  if (!msg?.scheduled_for) return false;
  const t = new Date(msg.scheduled_for).getTime();
  return Number.isFinite(t) && t > nowMs;
}

/** Where a note sits on the timeline: its schedule while queued, else written_at. */
export function effectiveAt(msg) {
  return (msg && (msg.scheduled_for || msg.created_at)) || '';
}

/** Local date + time for schedule banners, e.g. `Fri 13 Dec 2026, 09:00`. */
export function formatLocalDateTime(iso) {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso || '');
  return d.toLocaleString([], {
    weekday: 'short',
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/** Relative countdown for queued notes, e.g. `in 2 days` / `in 45 min`. */
export function formatCountdown(iso, nowMs = Date.now()) {
  const ms = new Date(iso).getTime() - nowMs;
  if (!Number.isFinite(ms)) return '';
  if (ms <= 0) return 'due now';
  const mins = Math.max(1, Math.round(ms / 60000));
  if (mins < 60) return `in ${mins} min`;
  const hours = Math.round(mins / 60);
  if (hours < 24) return `in ${hours} h`;
  const days = Math.round(hours / 24);
  if (days < 60) return `in ${days} day${days === 1 ? '' : 's'}`;
  return `in ${Math.max(1, Math.round(days / 30))} mo`;
}

/** Local `HH:MM` for a scheduled note, e.g. `09:00`. */
export function formatLocalTime(iso) {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

export function hasRichMarkers(body) {
  return /:::|<(Callout|QuoteFrame|Takeaway|KeyPoints|Steps|Timeline|ProsCons|Accordion|Tabs|Checklist|Terminal|Definition|Spoiler|Quiz|Stat|Progress|Embed|Highlight|Badge|Kbd)\b/.test(
    body || ''
  );
}

export function openLightbox(src) {
  const ov = document.getElementById('lightboxOverlay');
  const img = document.getElementById('lightboxImg');
  if (!ov || !img) return;
  img.src = src;
  ov.hidden = false;
}

let toastTimer = null;
let toastUndoAction = null;

export function showToast(text, undoFn = null, durationMs = 5500) {
  if (toastTimer) clearTimeout(toastTimer);
  const toast = document.getElementById('undoToast');
  const label = document.getElementById('undoToastText');
  const btn = document.getElementById('undoToastBtn');
  label.textContent = text;
  toastUndoAction = undoFn;
  btn.hidden = !undoFn;
  toast.hidden = false;
  toastTimer = setTimeout(() => {
    toast.hidden = true;
    toastUndoAction = null;
  }, durationMs);
}

export function wireGlobalToastAndLightbox() {
  document.getElementById('undoToastBtn')?.addEventListener('click', async () => {
    if (!toastUndoAction) return;
    const fn = toastUndoAction;
    toastUndoAction = null;
    if (toastTimer) clearTimeout(toastTimer);
    document.getElementById('undoToast').hidden = true;
    await fn();
  });
  document.getElementById('lightboxOverlay')?.addEventListener('click', () => {
    document.getElementById('lightboxOverlay').hidden = true;
  });
}

export function showConfirmDialog(title, desc, okLabel = 'Confirm', danger = false) {
  return new Promise((resolve) => {
    const dlg = document.getElementById('confirmModal');
    document.getElementById('confirmTitle').textContent = title;
    document.getElementById('confirmDesc').textContent = desc;
    const okBtn = document.getElementById('confirmOkBtn');
    const cancelBtn = document.getElementById('confirmCancelBtn');
    okBtn.textContent = okLabel;
    okBtn.classList.toggle('danger', danger);

    const cleanup = (val) => {
      okBtn.removeEventListener('click', onOk);
      cancelBtn.removeEventListener('click', onCancel);
      dlg.removeEventListener('cancel', onCancel);
      if (dlg.open) dlg.close();
      resolve(val);
    };
    const onOk = () => cleanup(true);
    const onCancel = () => cleanup(false);

    okBtn.addEventListener('click', onOk);
    cancelBtn.addEventListener('click', onCancel);
    dlg.addEventListener('cancel', onCancel);
    dlg.showModal();
  });
}

export function hydrateRichContent(root, { onWikiClick, onChecklistToggle } = {}) {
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
        panels.forEach((p, j) => {
          p.hidden = j !== idx;
        });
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
        setTimeout(() => {
          btn.textContent = t;
        }, 1100);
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
  root.querySelectorAll('.oru-accordion summary').forEach((el) => {
    el.addEventListener('click', (ev) => ev.stopPropagation());
  });
  root.querySelectorAll('.oru-check-item input[type="checkbox"]').forEach((chk, idx) => {
    chk.addEventListener('click', (ev) => ev.stopPropagation());
    chk.addEventListener('change', () => {
      if (onChecklistToggle) onChecklistToggle(idx, chk.checked);
    });
  });
  root.querySelectorAll('a.wiki-link[data-wiki-slug]').forEach((a) => {
    a.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const slug = a.getAttribute('data-wiki-slug');
      if (slug && onWikiClick) onWikiClick(slug);
    });
  });
  root.querySelectorAll('img').forEach((img) => {
    img.addEventListener('click', (ev) => {
      ev.stopPropagation();
      openLightbox(img.src);
    });
  });
}

export function guessMediaMime(filename) {
  const low = String(filename || '').toLowerCase();
  if (low.endsWith('.opus') || low.endsWith('.ogg') || low.endsWith('.oga')) return 'audio/ogg';
  if (low.endsWith('.mp3')) return 'audio/mpeg';
  if (low.endsWith('.m4a')) return 'audio/mp4';
  if (low.endsWith('.wav')) return 'audio/wav';
  if (low.endsWith('.flac')) return 'audio/flac';
  if (low.endsWith('.aac')) return 'audio/aac';
  if (low.endsWith('.webm')) return 'audio/webm';
  if (low.endsWith('.mp4') || low.endsWith('.m4v')) return 'video/mp4';
  if (low.endsWith('.png')) return 'image/png';
  if (low.endsWith('.jpg') || low.endsWith('.jpeg')) return 'image/jpeg';
  if (low.endsWith('.webp')) return 'image/webp';
  if (low.endsWith('.gif')) return 'image/gif';
  if (low.endsWith('.svg')) return 'image/svg+xml';
  if (low.endsWith('.pdf')) return 'application/pdf';
  return 'application/octet-stream';
}

/**
 * Shares a local book media file to an external app (TTS/STT/Whisper, Telegram, Notes, Drive, etc.):
 * 1. Native Android Share Sheet via `window.OruAndroid.shareMediaFile` (`Intent.ACTION_SEND`)
 * 2. Standard Web Share API (`navigator.share({ files })`) when supported
 * 3. Desktop fallback: reveals file in OS File Manager & copies its local path for instant import.
 */
export async function shareMediaFile(bookSlug, filename, label = '') {
  const cleanName = label || filename;
  const mime = guessMediaMime(filename);
  const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;

  // 1. Native Android Intent.ACTION_SEND via MediaShareProvider
  if (window.OruAndroid?.shareMediaFile) {
    try {
      const ok = window.OruAndroid.shareMediaFile(bookSlug, filename, mime);
      if (ok) return;
    } catch {}
  }

  // 2. Standard Web Share API with File object (modern browsers & mobile WebViews)
  if (navigator.share && navigator.canShare) {
    try {
      const resp = await fetch(src);
      if (resp.ok) {
        const blob = await resp.blob();
        const file = new File([blob], cleanName, { type: blob.type || mime });
        if (navigator.canShare({ files: [file] })) {
          await navigator.share({ files: [file], title: cleanName });
          return;
        }
      }
    } catch (err) {
      if (err?.name === 'AbortError') return;
    }
  }

  // 3. Desktop fallback: reveal file in OS file manager & copy local path for instant drag/paste
  try {
    const res = await api(
      `/api/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}/reveal`,
      { method: 'POST' }
    );
    if (res?.path) {
      try { await navigator.clipboard?.writeText(res.path); } catch {}
      showToast(`📁 Opened folder & copied path — drag or paste into your TTS / target app`);
      return;
    }
  } catch {}

  // 4. Final fallback: trigger direct browser download
  const a = document.createElement('a');
  a.href = src;
  a.download = cleanName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  showToast(`⬇ Downloaded ${cleanName}`);
}

export function buildMediaContextActions(bookSlug, filename, label = '') {
  const cleanName = label || filename;
  const src = `/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}`;
  const isAndroid = Boolean(window.OruAndroid?.isAndroid?.());
  const actions = [
    {
      label: '📤 Share to App (TTS / External)…',
      onClick: () => shareMediaFile(bookSlug, filename, cleanName),
    },
  ];
  if (!isAndroid) {
    actions.push(
      {
        label: '📂 Open with Default App',
        onClick: async () => {
          try {
            await api(
              `/api/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}/open-external`,
              { method: 'POST' }
            );
          } catch (err) {
            showToast(err.message);
          }
        },
      },
      {
        label: '📁 Show in File Manager',
        onClick: async () => {
          try {
            const res = await api(
              `/api/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}/reveal`,
              { method: 'POST' }
            );
            if (res?.path) showToast(`📁 Revealed: ${res.path}`);
          } catch (err) {
            showToast(err.message);
          }
        },
      },
      {
        label: '📋 Copy Local File Path',
        onClick: async () => {
          try {
            const res = await api(
              `/api/media/${encodeURIComponent(bookSlug)}/${encodeURIComponent(filename)}/reveal`,
              { method: 'POST' }
            );
            if (res?.path) {
              await navigator.clipboard?.writeText(res.path);
              showToast('📋 Copied local file path');
            }
          } catch (err) {
            showToast(err.message);
          }
        },
      }
    );
  }
  actions.push({
    label: '⬇ Download File',
    onClick: () => {
      const a = document.createElement('a');
      a.href = src;
      a.download = cleanName;
      document.body.appendChild(a);
      a.click();
      a.remove();
    },
  });
  return actions;
}
