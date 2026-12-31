// Crisp inline SVG icon library for functional Oru Studio UI controls
// (QR code, QR scanner, composer actions, overflow menus, typography).
// Zero external dependencies; uses `currentColor` for seamless Light & Dark theme harmony.

const ICON_PATHS = {
  // Recognizable 3-corner QR code matrix icon
  qrCode:
    '<rect x="3" y="3" width="6.5" height="6.5" rx="1.2"/>' +
    '<rect x="5" y="5" width="2.5" height="2.5" fill="currentColor" stroke="none"/>' +
    '<rect x="14.5" y="3" width="6.5" height="6.5" rx="1.2"/>' +
    '<rect x="16.5" y="5" width="2.5" height="2.5" fill="currentColor" stroke="none"/>' +
    '<rect x="3" y="14.5" width="6.5" height="6.5" rx="1.2"/>' +
    '<rect x="5" y="16.5" width="2.5" height="2.5" fill="currentColor" stroke="none"/>' +
    '<path d="M14.5 14.5h2.5v2.5h-2.5zM18.5 14.5H21v2.5M14.5 18.5H17V21M19 19h2v2"/>',

  // QR viewfinder scanner frame
  qrScan:
    '<path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/>' +
    '<path d="M7.5 12h9"/>' +
    '<rect x="7.5" y="7.5" width="3" height="3" rx="0.5"/>' +
    '<rect x="13.5" y="13.5" width="3" height="3" rx="0.5"/>',

  plus: '<path d="M12 5v14M5 12h14"/>',

  paperclip:
    '<path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48"/>',

  mic:
    '<rect x="9" y="2.5" width="6" height="11" rx="3"/>' +
    '<path d="M5 10.5a7 7 0 0 0 14 0M12 17.5V21M8.5 21h7"/>',

  clock:
    '<circle cx="12" cy="12" r="9"/>' +
    '<path d="M12 7v5l3.2 2"/>',

  smile:
    '<circle cx="12" cy="12" r="9"/>' +
    '<path d="M8.5 14.2a4.2 4.2 0 0 0 7 0"/>' +
    '<circle cx="9.2" cy="10" r="0.9" fill="currentColor" stroke="none"/>' +
    '<circle cx="14.8" cy="10" r="0.9" fill="currentColor" stroke="none"/>',

  send:
    '<path d="M21 3 10.5 13.5"/>' +
    '<path d="M21 3 14.2 21l-3.7-7.5L3 9.8 21 3Z"/>',

  moreHorizontal:
    '<circle cx="5.5" cy="12" r="1.4" fill="currentColor" stroke="none"/>' +
    '<circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none"/>' +
    '<circle cx="18.5" cy="12" r="1.4" fill="currentColor" stroke="none"/>',

  moreVertical:
    '<circle cx="12" cy="5.5" r="1.4" fill="currentColor" stroke="none"/>' +
    '<circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none"/>' +
    '<circle cx="12" cy="18.5" r="1.4" fill="currentColor" stroke="none"/>',

  download:
    '<path d="M12 3v12m0 0-4.5-4.5M12 15l4.5-4.5M4 19h16"/>',

  upload:
    '<path d="M12 16V4m0 0-4.5 4.5M12 4l4.5 4.5M4 19h16"/>',

  sparkles:
    '<path d="M12 3l1.6 4.4L18 9l-4.4 1.6L12 15l-1.6-4.4L6 9l4.4-1.6L12 3Z"/>' +
    '<path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8L19 15Z"/>',

  typography:
    '<path d="M4 7V5h16v2M12 5v14M8.5 19h7"/>',

  trash:
    '<path d="M4 7h16M9 7V4.5A1.5 1.5 0 0 1 10.5 3h3A1.5 1.5 0 0 1 15 4.5V7M6.5 7l.8 12.2A1.8 1.8 0 0 0 9.1 21h5.8a1.8 1.8 0 0 0 1.8-1.8L17.5 7"/>',
};

export function iconSvg(name, size = 16, extraClass = '') {
  const inner = ICON_PATHS[name];
  if (!inner) return '';
  const cls = extraClass ? `oru-ico ${extraClass}` : 'oru-ico';
  return `<svg class="${cls}" viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`;
}
