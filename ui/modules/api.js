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

export function formatDateHeading(isoDate) {
  if (!isoDate) return '';
  const d = new Date(`${isoDate}T12:00:00Z`);
  if (Number.isNaN(d.getTime())) return isoDate;
  const now = new Date();
  const todayStr = now.toISOString().slice(0, 10);
  const yestStr = new Date(Date.now() - 86400000).toISOString().slice(0, 10);
  if (isoDate === todayStr) return 'Today';
  if (isoDate === yestStr) return 'Yesterday';
  return d.toLocaleDateString([], { year: 'numeric', month: 'long', day: 'numeric' });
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
