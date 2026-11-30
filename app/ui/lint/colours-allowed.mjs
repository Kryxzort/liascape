// The literal colours app/ui/src may hold outside the theme variables, each with why (lint/colours.mjs). An entry matches a
// literal when every field it has does: `file` (path from app/ui), `sel` (the CSS rule's selector), `prop` (the CSS
// property; a TSX style key in CSS spelling), `literal` (the colour as written), `value` (the whole value). Keep each one
// as narrow as its reason; an entry nothing matches fails the lint. Marks drawn on a wallpaper's picture take
// --on-pic / --on-pic-shade (index.css :root), never a literal here.
const BLACK = /^(#000(0|000)?|rgba?\(\s*0\s*,\s*0\s*,\s*0\s*(,\s*[\d.]+\s*)?\)|black)$/;
export const ALLOWED = [
  { why: "black depth shadows and the halo under text over the live wallpaper: a shadow is darkness under the element, the same in every theme (.claude/rules/ui/design.md § Every new UI element, Transparency)",
    prop: /^(box-shadow|text-shadow|filter)$/, literal: BLACK },
  { why: "a scrim dims whatever is under it toward black, whatever the theme (the sidebar's and the filter drawer's below 900 px)",
    sel: /^\.(side|wf)-scrim$/, prop: /^background$/, literal: BLACK },
  { why: "a mask is alpha only: its black is fully opaque, no colour of it shows",
    prop: /^mask(-image)?$/, literal: BLACK },
  { why: "a video's stage letterboxes in black, as every player does: the theme's darkest isn't black in a light theme",
    sel: /^\.(yt-stage|tr-preview)$/, prop: /^background$/, literal: /^#000$/ },
  { why: "a QR code needs its white quiet zone to scan, in every theme",
    sel: /^\.qr-box$/, prop: /^background$/, literal: /^#fff$/ },
  { why: "the loading shimmer is white light passing over the placeholder: a sheen, not a theme colour",
    sel: /^\.skel::after$/, prop: /^background$/, literal: /^rgba\(255,255,255,\.(10|27)\)$/ },
  { why: "the solid danger button's letters: one dark ink that reads on every theme's red (the accent has --accent-fg, danger has no ink of its own)",
    sel: /^\.btn\.danger\.solid$/, prop: /^color$/, literal: /^#1a1015$/ },
];
