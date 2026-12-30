'use strict';

const android = !!window.FilirohAndroid;
if (android) document.documentElement.classList.add('android');

// Only native code reads local files or communicates with Iroh.
let sequence = 0;
const requests = new Map();
function call(cmd, fields = {}) {
  return new Promise((resolve, reject) => {
    const seq = ++sequence;
    const timeout = setTimeout(() => {
      requests.delete(seq);
      reject(new Error('Filiroh ne répond pas. Réessayez dans un instant.'));
    }, fields?.paths || ['pick', 'group_pick', 'directory_pick', 'choose_folder', 'choose_photo',
      'download_update', 'install_update'].includes(cmd)
      || (android && ['reveal', 'room_reveal'].includes(cmd)) ? 3600000 : 30000);
    requests.set(seq, {resolve, reject, timeout});
    try {
      window.ipc.postMessage(JSON.stringify({seq, cmd, ...fields}));
    } catch (error) {
      window.reply(seq, null, error.message);
    }
  });
}
window.reply = (seq, data, error) => {
  const request = requests.get(seq);
  if (!request) return;
  requests.delete(seq);
  clearTimeout(request.timeout);
  if (error) request.reject(new Error(error));
  else request.resolve(data);
};

const $ = selector => document.querySelector(selector);
const app = $('#app'), modal = $('#modal');
const escapeHtml = value => String(value ?? '').replace(/[&<>"']/g,
  char => ({'&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'})[char]);
const icons = {
  people: 'M15 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M12.5 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM16 3.5a3.8 3.8 0 0 1 0 7.3M18 15a4.5 4.5 0 0 1 4 4.5V21',
  edit: 'M4 20l5.5-1.6L21 6.9a2 2 0 0 0 0-2.8L19.9 3a2 2 0 0 0-2.8 0L5.6 14.5 4 20Zm11-15 4 4M5.6 14.5l4 4',
  branch: 'M5 4v11a3 3 0 0 0 3 3h12m-5-5 5 5-5 5',
  right: 'M9 5l7 7-7 7',
  add: 'M12 5v14M5 12h14',
  send: 'M3 9.5 21 3l-6.5 18-3-8.5L3 9.5Zm8.5 3L21 3',
  clip: 'M20 11 11 20a5.65 5.65 0 0 1-8-8l9-9a4 4 0 0 1 5.65 5.65l-8.8 8.8a2.1 2.1 0 0 1-3-3L14 6.3',
  wifi: 'M2 8a15 15 0 0 1 20 0M5 12a10.5 10.5 0 0 1 14 0m-11 4a6 6 0 0 1 8 0m-4 3h.1',
  globe: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20m-10 10c-6-4-6-16 0-20 6 4 6 16 0 20Z',
  external: 'M14 4h6v6m0-6L10 14M10 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-5',
  copy: 'M9 10a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2ZM15 5V4a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h.5',
  person: 'M16 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM4 21a8 7 0 0 1 16 0',
  camera: 'M3 6h4l2-3h6l2 3h4q1 0 1 1v12q0 1-1 1H3q-1 0-1-1V7q0-1 1-1ZM16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0Z',
  invite: 'M14 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM2 21a8 7 0 0 1 13-5m4-7v6m-3-3h6',
  id: 'M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2Zm7 5a2 2 0 1 1-4 0 2 2 0 1 1 4 0Zm-5.5 5.5q3.5-4 7 0M15 10h4m-4 4h3',
  search: 'M17.5 10.5a7 7 0 1 1-14 0 7 7 0 0 1 14 0ZM16 16l5 5',
  gear: 'M14.4 3 15 5l2 .95 2-.45 2.5 4-1.6 1.5v2l1.6 1.5-2.5 4-2-.45L15 19l-.6 2h-5l-.5-2-2-.95-2 .45-2.5-4L4 13v-2L2.4 9.5l2.5-4 2 .45L9 5l.4-2Zm1 9a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 1 1 6.8 0Z',
  download: 'M12 3v12m-5-5 5 5 5-5M4 16v3q0 2 2 2h12q2 0 2-2v-3',
  file: 'M6 2h8l6 6v12q0 2-2 2H6q-2 0-2-2V4q0-2 2-2Zm7 .5V9h6.5M8 13h8m-8 4h5',
  folder: 'M4 5h6l2 3h8q2 0 2 2v8q0 2-2 2H4q-2 0-2-2V7q0-2 2-2Zm-1 6h18',
  x: 'M6 6l12 12M6 18 18 6',
  arrow: 'M4 12h16m-7-7 7 7-7 7',
  down: 'M5 9l7 7 7-7',
  lock: 'M6 10h12q2 0 2 2v7q0 2-2 2H6q-2 0-2-2v-7q0-2 2-2Zm1 0V7a5 5 0 1 1 10 0v3m-5 4v3',
  info: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM12 11v6m0-10v.25',
  check: 'M4 12l5 5L20 6',
  clock: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM12 6v6l4 2',
  retry: 'M20 12a8 8 0 1 1-2-5l2 2m0-6v6h-6',
  pause: 'M8 5v14m8-14v14',
  block: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM5 5l14 14',
  trash: 'M3 6h18m-5 0-1-3H9L8 6M5 6l1 14q0 1 1 1h10q1 0 1-1l1-14m-9 4v7m4-7v7',
  chat: 'M21 11.5a9.5 8.5 0 0 1-13 8L3 21l1-5a9.5 8.5 0 1 1 17-4.5Z',
};
function icon(name, size = 20) {
  return `<svg class="icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${icons[name]}"/></svg>`;
}
const brand = '<svg aria-hidden="true" class="brand"><use href="#brand"/></svg>Filiroh';
const scene = '<svg class="scene" preserveAspectRatio="xMidYMin slice" viewBox="0 0 500 510" aria-hidden="true"><use href="#landscape"/></svg>';
function tool(action, glyph, label, cls = '') {
  return `<button type="button" class="tool ${cls}" data-action="${action}" title="${label}" aria-label="${label}">${icon(glyph)}</button>`;
}
const backButton = android ? tool('home','arrow','Retour à la liste','back') : '';
function initials(name) {
  const words = name.trim().split(/\s+/);
  const last = words.length > 1 ? words.at(-1) : '';
  return escapeHtml(([...words[0]].shift() || '?').toUpperCase() + ([...last].shift() || '').toUpperCase());
}
const avatarTone = id => 'tone' + ((parseInt(id.slice(0, 3), 16) || 0) % 6);
const portrait = src => src ? `<img alt="" draggable="false" src="${escapeHtml(src)}">` : '';
let photos = new Map();
function avatar(contact, showPresence = true) {
  const {id, kind} = contact;
  const visible = !['incoming','outgoing','blocked'].includes(kind);
  return `<span class="avatar ${avatarTone(id)}" aria-hidden="true" ${visible ? `data-avatar="${escapeHtml(id)}"` : ''}>
    ${initials(contact.name || id.slice(0, 2))}${visible ? portrait(photos.get(id)) : ''}
    ${showPresence && kind === 'friend' ? `<i class="dot ${contact.route}"></i>` : ''}</span>`;
}
// Les bulles et les formulaires ouverts sont conservés entre deux lectures.
// Actualiser leur image sans remplacer le texte sélectionné ou les cases cochées.
function refreshPhotos() {
  const previous = photos;
  photos = new Map();
  for (const [id, hash] of Object.entries(state.photos || {})) {
    if (/^[a-f0-9]{64}$/i.test(hash)) photos.set(id, '/photo/' + hash);
  }
  if (photos.size === previous.size && [...photos].every(([id,path]) => previous.get(id) === path)) return;
  for (const node of document.querySelectorAll('[data-avatar]')) {
    const id = node.dataset.avatar, path = photos.get(id);
    if (path === previous.get(id)) continue;
    node.querySelector('img')?.remove();
    if (path) node.insertAdjacentHTML('afterbegin', portrait(path));
  }
}
document.addEventListener('error', ({target}) => {
  if (target.matches?.('.avatar img')) target.remove();
}, true);
const normalize = text => String(text ?? '').toLowerCase().normalize('NFD').replace(/\p{M}/gu,'');
const shortId = id => id.slice(0, 10) + '…' + id.slice(-10);
const contactName = c => c.name || shortId(c.id);
const clockFormat = new Intl.DateTimeFormat('fr-FR', {hour:'2-digit',minute:'2-digit'});
const shortDate = new Intl.DateTimeFormat('fr-FR', {day:'2-digit',month:'2-digit'});
const longDate = new Intl.DateTimeFormat('fr-FR', {dateStyle:'long'});
const volumeFormat = new Intl.NumberFormat('fr-FR', {maximumFractionDigits:1});
const time = ts => clockFormat.format(ts);
const day = ts => new Date(ts).toDateString();
function when(ts, detailed = false) {
  if (!ts) return '';
  const yesterday = new Date();
  yesterday.setDate(yesterday.getDate() - 1);
  if (day(ts) === day(Date.now())) return detailed ? 'Aujourd’hui' : time(ts);
  if (day(ts) === day(yesterday)) return 'Hier';
  return (detailed ? longDate : shortDate).format(ts);
}
function bytes(n) {
  const units = ['o', 'Ko', 'Mo', 'Go', 'To'];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
  return volumeFormat.format(n) + ' ' + units[i];
}

let state, peer = '', groupId = '', roomId = '', limit = 100, filesOnly = false;
let dropped = null, lastRead = '', lastMessage = '', query = '';
const drafts = new Map();
const draftKey = () => roomId ? 'room-' + roomId : groupId ? 'group-' + groupId : peer;
function contact(id = peer) { return state.contacts.find(c => c.id === id); }
function toast(message, error = false) {
  const node = document.createElement('div');
  node.className = error ? 'toast error' : 'toast';
  node.textContent = message;
  const container = modal.open ? $('#errors') : $('#toasts');
  container.replaceChildren(node);
  setTimeout(() => node.remove(), error ? 7000 : 3200);
}
function report(error) { toast(error.message || String(error), true); }
function update(selector, html) {
  const node = $(selector);
  if (!node || node.cache === html) return;
  node.cache = html;
  node.innerHTML = html;
}
const profileInitials = name => name.trim() ? initials(name) : icon('person',28);
function photoEditor(me) {
  const src = photos.get(me.id);
  return `<div class="photo-editor">
    <span id="photo-preview" class="avatar ${avatarTone(me.id)}" aria-hidden="true">
      <span id="photo-initials">${profileInitials(me.name)}</span>${portrait(src)}
    </span>
    <div>
      <div class="photo-actions">
        <button type="button" class="plain" data-action="choose-photo" title="JPEG, PNG ou WebP · 20 Mio et 40 mégapixels maximum">${icon('camera',18)}
          <span>${src ? 'Modifier la photo' : 'Ajouter une photo'}</span>
        </button>
        <button type="button" class="plain danger" data-action="remove-photo" aria-label="Retirer la photo" ${src ? '' : 'hidden'}>Retirer</button>
      </div>
      <small>Visible par vos amis et les membres de vos discussions.</small>
    </div>
  </div>`;
}
async function editPhoto(form, remove) {
  if (form.dataset.busy || form.choosingPhoto) return;
  form.choosingPhoto = true;
  try {
    const data = remove ? '' : await call('choose_photo');
    if (data == null || !form.isConnected || (form.closest('dialog') && !modal.open)) return;
    // Un aperçu est propre à ce formulaire. Seul l'enregistrement modifie le profil.
    form.photo = data || (photos.has(state.me.id) ? '' : undefined);
    const preview = form.querySelector('#photo-preview');
    preview.querySelector('img')?.remove();
    if (data) preview.insertAdjacentHTML('beforeend', portrait('data:image/jpeg;base64,' + data));
    const choose = form.querySelector('[data-action=choose-photo]');
    choose.querySelector('span').textContent = data ? 'Modifier la photo' : 'Ajouter une photo';
    form.querySelector('[data-action=remove-photo]').hidden = !data;
    if (remove) choose.focus();
  } finally { form.choosingPhoto = false; }
}
function profileForm(initial) {
  const {me} = state;
  const radio = (value, label, details, glyph) => `
    <label class="mode">
      <input type="radio" name="internet" value="${value}" ${value === me.internet ? 'checked' : ''}>
      <span class="mode-icon">${icon(glyph, 23)}</span>
      <span><strong>${label}</strong><small>${details}</small></span>
    </label>`;
  return `<form id="profile">
    ${photoEditor(me)}
    <label class="field-label" for="name">Votre pseudo</label>
    <input required maxlength="32" id="name" name="name" autocomplete="off" placeholder="Par exemple, Alex" value="${escapeHtml(me.name)}" ${android ? '' : 'autofocus'}>
    <fieldset><legend class="field-label">Mode de connexion</legend>
      ${radio(true, 'Réseau local et Internet', 'À distance, avec un relais Iroh si besoin.', 'globe')}
      ${radio(false, 'Réseau local uniquement', 'Sur le même réseau, sans relais Internet.', 'wifi')}
    </fieldset>
    <button class="primary wide" type="submit">${initial ? 'Commencer' : 'Enregistrer'} ${icon(initial ? 'arrow' : 'check', 18)}</button>
  </form>`;
}
function welcome() {
  app.innerHTML = `<main class="welcome">
    <section class="poster">
      <div class="wordmark">${brand}</div>
      <h1>D’ici à l’autre<br>bout du monde<span>.</span></h1>
      ${scene}
    </section>
    <section class="setup">
      <div>
        <h2>Bienvenue sur Filiroh</h2>
        <p>Choisissez un pseudo pour vos échanges entre amis.</p>
        ${profileForm(true)}
        <p class="note">${icon('lock', 15)} Échanges chiffrés de bout en bout avec Iroh</p>
      </div>
    </section>
  </main>`;
  if (!android) $('#name').focus();
}
function shell() {
  app.innerHTML = `<main class="shell">
    <aside>
      <div class="brand-row">
        <button class="wordmark" data-action="home" title="Accueil">${brand}</button>
        ${android ? `<button class="primary" data-action="add">${icon('invite',18)} Ajouter un ami</button>` : tool('add','invite','Ajouter un ami','primary')}
      </div>
      <label class="search">${icon('search',18)}<input type="search" aria-label="Rechercher un ami, une discussion ou un groupe" id="search" placeholder="Ami, discussion, groupe"></label>
      <div id="contacts"></div>
      <div id="update-notice"></div>
      <div class="aside-footer">
        <button class="share" data-action="share">${icon('id')} Mon identifiant</button>
        <button class="self" title="Mon profil et mes réglages" data-action="settings" id="self"></button>
      </div>
    </aside>
    <section id="main"></section>
  </main>`;
}
function updatePane() {
  if (android) $('.shell').classList.toggle('view-open', !!(peer || roomId || groupId));
}
function loadSelection() {
  updatePane();
  $('#main').innerHTML = '<div class="loading">Chargement…</div>';
  refresh();
}
// Le bouton Retour d'Android dépile d'abord les panneaux superposés.
if (android) window.filirohBack = () => {
  const themes = $('#theme-picker');
  if (themes.open) themes.close();
  else if (modal.open) modal.close();
  else if ($('.filters') && !$('.filters').hidden) filters(false);
  else if (peer || roomId || groupId) select('');
  else if ($('#search')?.value) {
    $('#search').value = '';
    sidebar();
  } else return false;
  return true;
};
function sidebar() {
  draftsDirty = false;
  // Le téléphone n'affiche jamais la liste en même temps que le fil.
  if (android && (peer || roomId || groupId)) return;
  const {contacts, me} = state;
  const term = normalize($('#search').value.trim());
  const visible = contacts.filter(c => c.kind !== 'blocked' && (normalize(c.name).includes(term) || c.id.includes(term)));
  const group = (title, items) => !items.length ? '' : `<h3>${title}<span>${items.length}</span></h3>` + items.map(c => {
    const draft = drafts.get(c.id);
    const preview = c.kind === 'incoming' ? 'Souhaite vous ajouter'
      : c.kind === 'outgoing' ? 'Demande envoyée'
      : draft ? 'Brouillon · ' + draft : c.preview || 'Commencer à discuter';
    return `<button class="contact ${c.id === peer ? 'selected' : ''}" data-action="select" data-peer="${c.id}" aria-current="${c.id === peer}">
      ${avatar(c)}
      <span class="summary">
        <span><strong dir="auto">${escapeHtml(contactName(c))}</strong><time>${when(c.ts)}</time></span>
        <span><small dir="auto">${escapeHtml(preview)}</small>
        ${c.unread ? `<b>${c.unread}</b>` : c.kind === 'incoming' ? '<i class="indicator"></i>' : ''}</span>
      </span>
    </button>`;
  }).join('');
  const list = group('Demandes reçues', visible.filter(c => c.kind === 'incoming'))
    + roomList(term)
    + groupTree(term)
    + group('Conversations', visible.filter(c => c.kind === 'friend'))
    + group('En attente', visible.filter(c => c.kind === 'outgoing'));
  const noContacts = !term && !visible.length && !groupsById.size && !state.rooms?.length;
  const empty = android ? `<div class="vignette">${scene}</div><strong>Votre première conversation</strong>
    Ajoutez un ami sur le même Wi-Fi ou échangez vos identifiants Filiroh.` : `${icon('chat', 28)}Vos conversations<br>apparaîtront ici.`;
  update('#contacts', list + (noContacts ? `<div class="no-contacts">${empty}</div>` : ''));
  update('#self', `${avatar(me, false)}<span><strong dir="auto">${escapeHtml(me.name)}</strong>
    <small>${icon(me.internet ? 'globe' : 'wifi', 14)} ${me.internet ? 'Local et Internet' : 'Réseau local'}</small></span>${icon('gear')}`);
}
// Les groupes sont des listes personnelles. Le membre direct appartient à ce
// groupe précis, le destinataire peut aussi appartenir à l’un de ses descendants.
const groupsById = new Map(), subgroups = new Map(), audiences = new Map(), folded = new Set();
const foldedSections = new Set();
function sectionTitle(key, title, size, unread, collapsed, term) {
  const isRoom = key === 'rooms';
  const action = isRoom ? 'new-room' : 'new-group';
  const label = isRoom ? 'Créer une discussion de groupe' : 'Créer un groupe';
  const count = collapsed && unread ? `<span class="unread" title="Non lus">${unread}</span>`
    : size ? `<span>${size}</span>` : '';
  return `<h3>${size && !term ? `<button data-action="toggle-section" data-section="${key}" aria-expanded="${!collapsed}">${icon(collapsed ? 'right' : 'down',14)} ${title}</button>` : title}
    ${count}${size ? tool(action,'add',label) : ''}</h3>`;
}
const namesOrder = new Intl.Collator('fr', {numeric:true});
const byName = (a, b) => namesOrder.compare(a.name, b.name);
const childrenOf = id => subgroups.get(id) || [];
const countLabel = (n, term) => n + ' ' + term + (n > 1 ? 's' : '');
let allFriends = [];
let withChildren = true, confirmation = null;
const openBatches = new Set();

function indexGroups() {
  groupsById.clear();
  subgroups.clear();
  audiences.clear();
  allFriends = state.contacts.filter(c => c.kind === 'friend').sort(byName);
  const allowed = new Set(allFriends.map(c => c.id));
  for (const group of [...(state.groups || [])].sort(byName)) {
    const parent = group.parent || '';
    groupsById.set(group.id, group);
    if (!subgroups.has(parent)) subgroups.set(parent, []);
    subgroups.get(parent).push(group);
    audiences.set(group.id, new Set(group.members.filter(id => allowed.has(id))));
  }
  // Aggregate children before their parent, once per snapshot.
  const queue = [...childrenOf('')];
  for (const group of queue) queue.push(...childrenOf(group.id));
  for (const group of queue.reverse()) {
    if (group.parent) {
      const parent = audiences.get(group.parent);
      for (const id of audiences.get(group.id)) parent.add(id);
    }
  }
}

function ancestry(id) {
  const lineage = [];
  for (let g = groupsById.get(id); g; g = groupsById.get(g.parent)) lineage.unshift(g);
  return lineage;
}

function treeRows() {
  const all = [], stack = [...childrenOf('')].reverse();
  while (stack.length) {
    const g = stack.pop();
    all.push(g);
    stack.push(...[...childrenOf(g.id)].reverse());
  }
  return all;
}

function groupTree(term) {
  const rows = treeRows();
  const collapsed = !term && rows.length > 0 && foldedSections.has('groups');
  const matches = term && new Set(rows.filter(g => normalize(g.name).includes(term))
    .flatMap(g => ancestry(g.id).map(a => a.id)));
  const branch = rows.map(g => {
    const parents = ancestry(g.parent);
    if (term ? !matches.has(g.id) : parents.some(p => folded.has(p.id))) return '';
    const expanded = !!term || !folded.has(g.id);
    const name = escapeHtml(g.name);
    const size = audiences.get(g.id).size;
    const label = escapeHtml([...parents, g].map(p => p.name).join(' / '));
    return `<div class="tree-row ${g.id === groupId ? 'selected' : ''}" style="--level:${Math.min(5, parents.length)}">
      ${childrenOf(g.id).length && !term ? `<button data-action="toggle-group" data-group="${g.id}" aria-expanded="${expanded}"
        aria-label="${expanded ? 'Replier' : 'Déplier'} ${name}">${icon(expanded ? 'down' : 'right',16)}</button>` : '<span></span>'}
      <button data-action="select-group" data-group="${g.id}" aria-current="${g.id === groupId}" title="${label} · ${countLabel(size, 'destinataire')}">
        ${icon(parents.length ? 'branch' : 'people', parents.length ? 15 : 18)}
        <span dir="auto">${name}</span><small>${size}</small>
      </button></div>`;
  }).join('');
  return `<div class="group-tree">
    ${sectionTitle('groups','Listes de diffusion',rows.length,0,collapsed,term)}
    ${collapsed ? '' : branch || (rows.length ? '<small>Aucun groupe trouvé</small>' :
      `<button class="new-group" data-action="new-group">${icon('add',18)} Créer un groupe</button>`)}
  </div>`;
}

function selectGroup(id) {
  if (modal.open) modal.close();
  foldedSections.delete('groups');
  for (const ancestor of ancestry(groupsById.get(id)?.parent)) folded.delete(ancestor.id);
  groupId = id;
  peer = roomId = '';
  withChildren = true;
  openBatches.clear();
  if (!android) $('#search').value = '';
  loadSelection();
}

function recipientList(items, selected, title, labels = null) {
  return `<div class="people-tools">
      <strong>${title} <span id="checked-count" aria-live="polite"></span></strong>
      ${items.length ? '<button type="button" class="plain" data-action="check-all"></button>' : ''}
    </div>
    ${items.length > 6 ? `<label class="search">${icon('search',16)}<input type="search" id="search-people" placeholder="Rechercher un ami" aria-label="Rechercher un ami"></label>` : ''}
    <div class="person-list">
    ${items.map(c => `<label>
      <input type="checkbox" name="member" value="${c.id}" ${selected.has(c.id) ? 'checked' : ''}>
      ${avatar(c)}
      <span><strong dir="auto">${escapeHtml(contactName(c))}</strong><small>${shortId(c.id)}</small></span>
      <small>${labels?.get(c.id) || (c.route === 'offline' ? 'Hors ligne' : 'En ligne')}</small>
    </label>`).join('')}
    <small id="empty-people" hidden>Aucun ami trouvé.</small>
    ${!items.length ? `<p>${labels ? 'Ajoutez un ami pour pouvoir l’inviter.' : 'Ajoutez des amis pour les classer dans ce groupe.'}</p>` : ''}
    </div>`;
}
const checkedPeople = () => [...modal.querySelectorAll('input[name=member]:checked')].map(e => e.value);
function updateChecked() {
  const count = checkedPeople().length;
  $('#checked-count').textContent = count;
  const shown = [...modal.querySelectorAll('.person-list label:not([hidden]) input')];
  const checkAll = $('[data-action=check-all]');
  if (checkAll) {
    checkAll.hidden = !shown.length;
    $('#empty-people').hidden = !!shown.length;
    checkAll.textContent = shown.every(e => e.checked) ? 'Tout désélectionner' : 'Tout sélectionner';
  }
  const submit = $('#broadcast-confirm button[type=submit]');
  if (submit) {
    submit.disabled = !count;
    submit.innerHTML = icon('send',16) + ' Envoyer à ' + countLabel(count,'ami');
  }
  const editor = $('#room-editor');
  if (editor) {
    editor.querySelector('[type=submit]').disabled = (!count && !editor.dataset.room) || count > 63;
    $('#room-limit').hidden = count <= 63;
  }
}

function editGroup(current, parentId = '') {
  const parent = current?.parent || parentId;
  const options = treeRows().filter(g => !current || !ancestry(g.id).some(a => a.id === current.id));
  const title = current ? 'Modifier le groupe' : parent ? 'Créer un sous-groupe' : 'Créer un groupe';
  showModal(title, `<form id="group-editor" data-group="${current?.id || ''}">
    <label class="field-label" for="group-name">Nom du groupe</label>
    <input id="group-name" required maxlength="48" autofocus autocomplete="off"
      value="${escapeHtml(current?.name)}" placeholder="${parent ? 'Par exemple, Équipe technique' : 'Par exemple, Travail ou Amis'}">
    <label class="field-label" for="parent-id">Groupe parent</label>
    <select id="parent-id">
      <option value="">Aucun · Groupe principal</option>
      ${options.map(g => `<option ${parent === g.id ? 'selected' : ''} value="${g.id}">${escapeHtml(ancestry(g.id).map(a => a.name).join(' / '))}</option>`).join('')}
    </select>
    ${recipientList(allFriends, new Set(current?.members || []), 'Membres directs')}
    <div class="actions">
      ${current ? `<button type="button" class="danger plain" data-action="delete-group">${icon('trash',16)} Supprimer</button>` : ''}
      <button type="button" class="secondary" data-action="close">Annuler</button>
      <button type="submit" class="primary">${current ? 'Enregistrer' : 'Créer le groupe'}</button>
    </div>
  </form>`, 'group-editor');
  updateChecked();
}

function confirmGroupDelete() {
  const group = groupsById.get(groupId);
  const descendants = treeRows().filter(g => ancestry(g.id).some(a => a.id === groupId));
  showModal('Supprimer le groupe ?', `<p>Vous allez supprimer de cet appareil le groupe <strong dir="auto">${escapeHtml(group.name)}</strong>${descendants.length > 1 ? ' et tous ses sous-groupes (' + (descendants.length - 1) + ')' : ''}, ainsi que le suivi des envois.</p>
    <p>Les contacts, les conversations privées et les transferts en cours seront conservés.</p>
    <div class="actions">
      <button class="secondary" data-action="close" autofocus>Annuler</button>
      <button class="destructive" data-action="confirm-group-delete" data-group="${groupId}">Supprimer</button>
    </div>`);
}

function showGroup() {
  $('#main').innerHTML = `<div class="thread group-view">
    <header>
      ${backButton}
      <div id="group-heading"></div>
      <button class="secondary subgroup room-origin" data-action="room-from-group" aria-label="Créer une discussion avec les destinataires" title="Créer une discussion avec les destinataires">${icon('chat',17)} <span>Créer une discussion</span></button>
      <button class="secondary subgroup" data-action="new-child" aria-label="Créer un sous-groupe">${icon('add',17)} <span>Sous-groupe</span></button>
      ${tool('edit-group','edit','Modifier le groupe et ses membres')}
    </header>
    <div class="group-body">
      <div id="group-people"></div>
      <div id="history"></div>
    </div>
    <div class="group-footer">
      <div id="audience"></div>
      ${composer(true)}
    </div>
  </div>`;
  $('#text').value = drafts.get(draftKey()) || '';
  resizeComposer();
  $('.tree-row.selected')?.scrollIntoView({block:'nearest'});
}
function groupMembers(g, recursive) {
  const ids = recursive ? audiences.get(g.id) : new Set(g.members);
  return allFriends.filter(c => ids.has(c.id));
}
function updateGroup() {
  const g = groupsById.get(groupId), sub = childrenOf(groupId), parent = groupsById.get(g.parent);
  const direct = groupMembers(g,false), audience = groupMembers(g,withChildren);
  const online = audience.filter(c => c.route !== 'offline').length;
  update('#group-heading', `<span class="group-badge">${icon('people',24)}</span>
    <div>${parent ? `<button class="up-group" data-action="select-group" data-group="${parent.id}">${icon('branch',12)} <span>${escapeHtml(parent.name)}</span></button>`
    : '<small>Liste de diffusion</small>'}
    <h2 title="${escapeHtml(g.name)}" dir="auto">${escapeHtml(g.name)}</h2></div>`);
  update('#group-people', `${sub.length ? `<div class="group-line"><h4>Sous-groupes <small>${sub.length}</small></h4></div>
    <div class="children-list">${sub.map(child => `<button data-action="select-group" data-group="${child.id}">
      <span>${icon('people',18)}</span><div><strong dir="auto">${escapeHtml(child.name)}</strong>
      <small>${countLabel(audiences.get(child.id).size,'membre')}</small></div>${icon('right',15)}
    </button>`).join('')}</div>` : ''}
    <div class="group-line"><h4>Membres directs <small>${direct.length}</small></h4>
      <button class="plain" data-action="edit-group">${icon('invite',16)} ${direct.length ? 'Gérer les membres' : 'Ajouter des membres'}</button>
    </div>
    <div class="direct-list">${direct.slice(0,8).map(c => `<button title="Conversation avec ${escapeHtml(contactName(c))}" data-action="select" data-peer="${c.id}">
      ${avatar(c)}<span dir="auto">${escapeHtml(contactName(c))}</span></button>`).join('')}
      ${direct.length > 8 ? `<button data-action="edit-group">+ ${direct.length - 8} autres</button>` : ''}
      ${!direct.length ? `<p>${sub.length ? 'Ce groupe réunit uniquement ses sous-groupes.' : 'Ajoutez des amis ici ou créez un sous-groupe pour commencer.'}</p>` : ''}
    </div>`);
  update('#audience', `<span>${icon('people',17)} <strong>${countLabel(audience.length,'destinataire')}</strong>${audience.length ? `<small>${online} en ligne</small>` : ''}</span>
    ${sub.length ? `<label><input id="recursive" type="checkbox" ${withChildren ? 'checked' : ''}> Inclure les sous-groupes</label>` : ''}`);
  updateHistory();
  $('#compose [data-action=group-pick]').disabled = !audience.length;
  $('#compose [data-action=directory-pick]').disabled = !audience.length;
  $('#compose button[type=submit]').disabled = !audience.length || !$('#text').value.trim();
}

const isDirectory = file => file?.hash?.startsWith('tree1:') === true;
const fileIcon = file => isDirectory(file) ? 'folder' : 'file';
function fileSize(file) {
  return isDirectory(file)
    ? `<span title="Volume du transfert, index du dossier inclus">Dossier · ${bytes(file.size)}</span>`
    : bytes(file.size);
}
const transferRate = n => Number.isFinite(n) && n >= 0 ? bytes(n) + '/s' : '';
function fileRates(m) {
  const speed = m.status === 'transferring' ? transferRate(m.bytes_per_second) : '';
  const relay = transferRate(m.relay_bytes_per_second);
  return [speed && (m.streams > 1 ? 'Total ' : '') + speed, relay && 'Relais ' + relay].filter(Boolean).join(' · ');
}
function deliveryStatus(d, file) {
  const labels = {
    preparing:'Préparation', queued:'En attente', offered:'Proposé', transferring:'Envoi',
    done:'Envoyé', declined:'Refusé', cancelled:'Annulé', failed:'Échec', sent:'Distribué', paused:'En pause'
  };
  const progress = ['preparing','transferring'].includes(d.status) && file?.size
    ? ' · ' + Math.min(100, Math.floor(100 * d.progress / file.size)) + ' %' : '';
  const rate = fileRates(d);
  return (labels[d.status] || 'En attente') + progress + (rate ? ' · ' + rate : '');
}
function deliveryRow(d, file) {
  const c = contact(d.peer);
  const title = c ? contactName(c) : shortId(d.peer);
  return `<div class="delivery">
    <button data-action="select" data-peer="${d.peer}" ${c?.kind === 'friend' ? '' : 'disabled'}>
      ${c ? avatar(c,false) : icon('person',16)}<span dir="auto">${escapeHtml(title)}</span>${icon('arrow',14)}
    </button>
    <small class="status-${d.status}" title="${escapeHtml(d.error)}">${deliveryStatus(d,file)}</small>
  </div>`;
}
function broadcastRate(b) {
  let total = null;
  for (const d of b.deliveries) {
    if (d.status === 'transferring' && Number.isFinite(d.bytes_per_second))
      total = (total ?? 0) + d.bytes_per_second;
  }
  return total === null ? '' : ' · ' + transferRate(total);
}
function updateHistory() {
  const batches = state.broadcasts || [];
  const cards = [...batches].reverse().map(b => {
    const total = b.deliveries.length;
    const complete = b.deliveries.filter(d => ['sent','done'].includes(d.status)).length;
    const failed = b.deliveries.some(d => ['failed','declined','cancelled'].includes(d.status));
    const details = openBatches.has(b.id);
    return `<article class="broadcast">
      <button class="delivery-head" data-action="show-deliveries" data-batch="${b.id}" aria-expanded="${details}">
        <span class="${b.file ? 'file-mark' : 'mail-mark'}">${icon(b.file ? fileIcon(b.file) : 'chat', 19)}</span>
        <span class="broadcast-subject">
          <strong dir="auto">${escapeHtml(b.file?.name || b.text)}</strong>
          <small>${when(b.ts,true)} · ${time(b.ts)}${b.file ? ' · ' + fileSize(b.file) : ''}<span class="broadcast-rate">${broadcastRate(b)}</span></small>
        </span>
        <span class="broadcast-summary ${complete === total ? 'delivered' : failed ? 'issue' : ''}">
          ${icon(complete === total ? 'check' : failed ? 'info' : 'clock',15)} ${complete} / ${total}
        </span>
        ${icon(details ? 'down' : 'right',17)}
      </button>
      ${details ? `<div class="delivery-list">${b.deliveries.map(d => deliveryRow(d,b.file)).join('')}</div>` : ''}
    </article>`;
  }).join('');
  update('#history', `<div class="group-line"><h4>Envois du groupe</h4>${batches.length === 100 ? '<small>100 derniers envois</small>' : ''}</div>
    ${cards || `<div class="first-broadcast">${icon('send', 22)}
      <div><strong>Un envoi, une copie par ami</strong>
        <p>Écrivez un message ou ajoutez des fichiers. Vous pourrez vérifier les destinataires avant l’envoi.</p></div>
    </div>`}`);
}

function reviewBroadcast(payload, directories = []) {
  const g = groupsById.get(groupId);
  if (!g || modal.open) return;
  const items = groupMembers(g,withChildren);
  if (!items.length) return toast('Ajoutez des membres ou incluez les sous-groupes pour envoyer.', true);
  confirmation = {group:g.id, recursive:withChildren, ...payload};
  const subject = payload.paths
    ? fileList(payload.paths, directories)
    : `<div class="broadcast-text" dir="auto">${escapeHtml(payload.text)}</div>`;
  showModal('Vérifier l’envoi', `<form id="broadcast-confirm">
    <div class="broadcast-preview">
      <strong>${icon('people',17)} ${escapeHtml(ancestry(g.id).map(a => a.name).join(' / '))}</strong>
      ${childrenOf(g.id).length ? `<small>${withChildren ? 'Sous-groupes inclus' : 'Membres directs seulement'}</small>` : ''}
      ${subject}
    </div>
    ${recipientList(items, new Set(items.map(c => c.id)), 'Destinataires')}
    <p class="private-note">${icon('lock',15)} <span>Chacun reçoit une seule copie dans sa conversation privée. Les autres destinataires restent invisibles.</span></p>
    <div class="actions">
      <button type="button" class="secondary" data-action="close">Annuler</button>
      <button type="submit" class="primary"></button>
    </div>
  </form>`, 'broadcast');
  updateChecked();
}

async function submitGroup(form) {
  const name = $('#group-name').value.trim(), parent = $('#parent-id').value || null;
  if (!name) return toast('Indiquez un nom de groupe.',true);
  const id = await call('group_save',{group:form.dataset.group,name,parent,members:checkedPeople()});
  for (const p of ancestry(parent)) folded.delete(p.id);
  if (form.isConnected) selectGroup(id);
}

async function submitBroadcast(form) {
  const recipients = checkedPeople();
  if (!recipients.length || !confirmation) return;
  const message = confirmation;
  let n;
  try {
    n = await sendSelection('group_send',{...message, recipients});
  } catch (error) {
    // The native file selection can only be used once.
    if (message.paths && form.isConnected) modal.close();
    throw error;
  }
  const key = 'group-' + message.group;
  if (message.text && drafts.get(key)?.trim() === message.text) {
    drafts.delete(key);
    if (groupId === message.group && $('#text')) {
      $('#text').value = '';
      resizeComposer();
    }
  }
  if (form.isConnected) {
    modal.close();
    if (groupId === message.group) {
      openBatches.clear();
      $('.group-body')?.scrollTo({top:0});
    }
  }
  toast('Envoi préparé pour ' + countLabel(n,'ami') + '.');
}


// Les participants admis peuvent échanger entre eux. La liste confirmée
// par le créateur reste indépendante des listes de diffusion privées.
const currentRoom = () => (state.rooms || []).find(r => r.id === roomId);
const canPost = r => r?.kind === 'owner' || r?.kind === 'joined';
const archived = r => r?.kind === 'left' || r?.kind === 'closed';
const roomMark = () => `<span class="room-mark">${icon('chat',22)}</span>`;
const everyone = r => r.members.filter(m => m.kind !== 'invited');
const memberCount = r => {
  const count = everyone(r).length, invited = r.members.length - count;
  return countLabel(count,'membre') + (invited ? ' · ' + countLabel(invited,'invitation') : '');
};

function roomList(term) {
  const rooms = (state.rooms || []).filter(r => normalize(r.name).includes(term));
  const collapsed = !term && rooms.length > 0 && foldedSections.has('rooms');
  const unread = rooms.reduce((sum,r) => sum + r.unread, 0);
  const rows = rooms.map(r => {
    const draft = drafts.get('room-' + r.id);
    const invited = r.kind === 'invited';
    const preview = invited ? 'Invitation reçue' : r.kind === 'closed' ? 'Discussion fermée'
      : r.kind === 'left' ? 'Discussion quittée' : draft ? 'Brouillon · ' + draft : r.preview || memberCount(r);
    return `<button class="contact room-row ${r.id === roomId ? 'selected' : ''} ${archived(r) ? 'archived' : ''}"
      data-action="select-room" data-room="${escapeHtml(r.id)}" aria-current="${r.id === roomId}">
      ${roomMark()}
      <span class="summary">
        <span><strong dir="auto">${escapeHtml(r.name)}</strong><time>${when(r.ts)}</time></span>
        <span><small dir="auto" class="${invited ? 'invited' : ''}">${escapeHtml(preview)}</small>
        ${invited ? '<i class="indicator"></i>' : r.unread ? `<b>${r.unread}</b>` : ''}</span>
      </span>
    </button>`;
  }).join('');
  return `<div class="group-tree room-list">
    ${sectionTitle('rooms','Discussions de groupe',rooms.length,unread,collapsed,term)}
    ${collapsed ? '' : rows || (term ? '<small>Aucune discussion trouvée</small>' : `<button class="new-group" data-action="new-room">${icon('add',18)} Créer une discussion</button>`)}
  </div>`;
}

function selectRoom(id) {
  if (modal.open) modal.close();
  foldedSections.delete('rooms');
  if (id === roomId && $('#text')) return $('#text').focus();
  if (!android) $('#search').value = '';
  peer = groupId = lastMessage = lastRead = query = '';
  roomId = id;
  limit = 100;
  filesOnly = false;
  loadSelection();
}

const rosterKey = r => r.members.map(m => m.id).sort().join(',');

function editRoom(room = null, source = null) {
  const selected = room ? room.members.filter(m => m.id !== state.me.id) : source ? groupMembers(source,withChildren) : [];
  const labels = new Map(room ? selected.map(m => [m.id, m.kind === 'invited' ? 'En attente' : 'Membre']) : []);
  const title = room ? 'Gérer la discussion' : 'Créer une discussion';
  const notice = room
    ? 'Décochez une personne pour la retirer. Les changements prennent effet à mesure que les appareils se synchronisent. Les nouveaux invités verront les échanges depuis leur invitation.'
    : 'Restez en ligne pour admettre les invités. Ensuite, les membres sous Filiroh 0.4 ou plus récent peuvent échanger sans vous. Les invités verront les pseudos et identifiants des membres.';
  showModal(title, `<form id="room-editor" data-room="${escapeHtml(room?.id)}" data-roster="${room ? escapeHtml(rosterKey(room)) : ''}">
    <label class="field-label" for="room-name">Nom de la discussion</label>
    <input id="room-name" required maxlength="48" autocomplete="off" autofocus placeholder="Par exemple, Vacances à la mer" value="${escapeHtml((room || source)?.name)}">
    ${source ? '<p class="room-tip">Les invités verront ce nom. La liste de diffusion d’origine et ses anciens envois resteront privés.</p>' : ''}
    ${recipientList(allFriends, new Set(selected.map(m => m.id)), room ? 'Participants' : 'Amis à inviter', labels)}
    <p id="room-limit" class="failure" hidden>Vous pouvez inviter jusqu’à 63 amis.</p>
    <p class="private-note">${icon('info',15)}<span>${notice}</span></p>
    <div class="actions">
      <button type="button" class="secondary" data-action="close">Annuler</button>
      ${!allFriends.length && !room ? `<button class="primary" type="button" data-action="add">${icon('invite',17)} Ajouter un ami</button>` : ''}
      <button type="submit" class="primary" ${!allFriends.length && !room ? 'hidden' : ''}>${room ? 'Enregistrer' : 'Créer et inviter'}</button>
    </div>
  </form>`, 'room-editor');
  updateChecked();
}

async function submitRoom(form) {
  const name = $('#room-name').value.trim(), members = checkedPeople();
  const id = form.dataset.room;
  if (!name) return toast('Indiquez le nom de la discussion.',true);
  if (!id && !members.length) return toast('Choisissez un ami à inviter.',true);
  let result = id;
  if (id) {
    const r = currentRoom();
    if (r?.id !== id || r.kind !== 'owner' || rosterKey(r) !== form.dataset.roster)
      return toast('La liste des participants a changé. Rouvrez la fenêtre pour la vérifier.',true);
    await call('room_edit',{room:id,name,members});
  } else {
    result = await call('room_create',{name,members});
  }
  if (form.isConnected && modal.open) {
    modal.close();
    if (!id) selectRoom(result);
    toast(id ? 'Discussion mise à jour.' : 'Discussion créée.');
  }
}

const roomRoute = member => {
  if (!member) return 'offline';
  if (member.id === state.me.id) return 'self';
  const route = member.route ?? contact(member.id)?.route;
  return route === 'direct' || route === 'relay' ? route : 'offline';
};
const linked = member => ['direct','relay'].includes(roomRoute(member));
const pendingSync = r => r.kind === 'joined' && !r.mesh;

function roomAccess(r) {
  if (pendingSync(r)) return 'Pour échanger sans le créateur, attendez la synchronisation avec son application Filiroh 0.4 ou plus récente.';
  if (r.kind === 'owner') return 'Vous gérez les admissions et la fermeture. Une fois admis, les membres sous Filiroh 0.4 ou plus récent peuvent échanger en votre absence.';
  return 'Vous pouvez échanger entre membres même si le créateur est hors ligne. Lui seul gère les admissions, modifie la discussion ou la ferme.';
}

function refreshRoomDetails(r) {
  update('#room-access', roomAccess(r));
  const top = $('#room-roster .roster')?.scrollTop || 0;
  update('#room-roster',roster(r));
  const list = $('#room-roster .roster');
  if (list) list.scrollTop = top;
}

// Une liaison absente n'exclut pas le passage par le créateur.
function roster(room) {
  return `<div class="roster">${room.members.map(m => {
    const role = m.kind === 'owner' ? 'Créateur' : m.kind === 'invited' ? 'En attente' : 'Membre';
    const show = canPost(room) && m.kind !== 'invited' && m.id !== state.me.id;
    const route = roomRoute(m);
    const path = {direct:'En ligne · Direct', relay:'En ligne · Relais Iroh', offline:'Hors ligne'}[route];
    const hint = route === 'offline' ? 'Aucune liaison avec cet appareil pour le moment.' :
      route === 'relay' ? 'Connexion via un relais Iroh' : 'Connexion directe à cet appareil';
    return `<div>
      ${show ? avatar({...m,kind:'friend',route}) : avatar(m,false)}
      <span><strong dir="auto">${escapeHtml(m.name)}</strong><small title="${escapeHtml(m.id)}">${escapeHtml(shortId(m.id))}</small></span>
      <small>${m.id === state.me.id ? 'Vous · ' : ''}${role}
        ${show ? `<span class="member-route ${route}" title="${hint}">${path}</span>` : ''}
      </small>
      <button type="button" class="tool" data-action="copy-member" data-peer="${escapeHtml(m.id)}" aria-label="Copier cet identifiant" title="Copier cet identifiant">${icon('copy',16)}</button>
    </div>`;
  }).join('')}</div>`;
}

function roomInvite(room) {
  const creator = contact(room.owner) || room.members.find(m => m.id === room.owner);
  update('#main .room-invite', `<div class="invite-panel">
    ${backButton}
    ${roomMark()}<h2 dir="auto">${escapeHtml(room.name)}</h2>
    <p><strong dir="auto">${escapeHtml(creator?.name || shortId(room.owner))}</strong> vous invite à une discussion de groupe. Votre admission sera confirmée quand vous serez tous les deux en ligne.</p>
    ${roster(room)}
    <p class="private-note">${icon('info',15)} <span>Les membres et les invités verront votre pseudo et votre identifiant. Votre photo sera aussi visible par les membres admis. Avec Filiroh 0.4 ou plus récent, vous pourrez échanger en l’absence du créateur.</span></p>
    <div class="actions">
      <button class="secondary" data-action="room-leave">Refuser</button>
      <button class="primary" data-action="room-accept">${icon('check',17)} Rejoindre la discussion</button>
    </div>
  </div>`);
}

function roomDetails() {
  const r = currentRoom();
  if (!r) return;
  const own = r.kind === 'owner';
  showModal('Détails de la discussion', `
    <div class="person">${roomMark()}<strong dir="auto">${escapeHtml(r.name)}</strong></div>
    ${archived(r) ? '<p>Cette discussion est disponible en lecture seule sur cet appareil.</p>' : `
      <p id="room-access"></p>
      <p>Les échanges passent par une connexion directe ou un relais Iroh. Le créateur peut aussi les transmettre si nécessaire. Pour télécharger un fichier ou un dossier, son auteur doit être en ligne.</p>
      <div class="people-tools"><strong>Participants</strong>
        ${own ? `<button class="plain" data-action="edit-room">${icon('edit',15)} Modifier</button>` : ''}
      </div>
      <div id="room-roster"></div>`}
    <div class="section management">
      ${archived(r) ? `<button class="plain danger" data-action="room-delete">${icon('trash',18)} Supprimer de cet appareil</button>`
        : `<button class="plain danger" data-action="room-leave">${icon('x',18)} ${own ? 'Fermer' : 'Quitter'} la discussion</button>`}
    </div>`, 'room-details');
  if (!archived(r)) refreshRoomDetails(r);
}

function confirmRoom(deleting) {
  const r = currentRoom();
  if (!r) return;
  const [title,warning,label] = deleting
    ? ['Supprimer de cet appareil','L’historique sera effacé sur cet appareil. Les fichiers déjà téléchargés seront conservés.', 'Supprimer']
    : r.kind === 'owner'
    ? ['Fermer la discussion','Les échanges cesseront sur chaque appareil dès réception de la fermeture. Les historiques locaux et les fichiers reçus seront conservés.', 'Fermer la discussion']
    : r.kind === 'invited'
    ? ['Refuser l’invitation','Vous ne recevrez aucun échange de cette discussion.', 'Refuser']
    : ['Quitter la discussion','Vous ne recevrez plus de messages et vos partages seront interrompus. Les échanges passés resteront lisibles.', 'Quitter'];
  showModal(title + ' ?', `<div class="person">${roomMark()}<strong dir="auto">${escapeHtml(r.name)}</strong></div>
    <p>${warning}</p>
    <div class="actions">
      <button class="secondary" data-action="close" autofocus>Retour</button>
      <button class="destructive" data-action="${deleting ? 'confirm-room-delete' : 'confirm-room-leave'}" data-room="${escapeHtml(r.id)}">${label}</button>
    </div>`, 'room-confirm');
}

function updateRoom(r) {
  const own = r.kind === 'owner', inactive = archived(r);
  const members = everyone(r), creator = members.find(m => m.id === r.owner);
  const online = members.filter(linked).length;
  const availability = online ? (online === 1 ? '1 autre en ligne' : online + ' autres en ligne') : 'Personne d’autre en ligne';
  const subtitle = inactive ? (r.kind === 'left' ? 'Discussion quittée' : 'Discussion fermée') :
    memberCount(r) + (members.length > 1 ? ' · ' + availability : '');
  update('#partner', `${roomMark()}<span><strong dir="auto" title="${escapeHtml(r.name)}">${escapeHtml(r.name)}</strong>
    <small title="${subtitle}">${android && !inactive ? memberCount(r) : subtitle}</small></span>`);
  const note = inactive ? 'Lecture seule. Votre historique et les fichiers reçus restent sur cet appareil.'
    : pendingSync(r) ? roomAccess(r)
    : own && members.length === 1 ? (r.members.length > 1
      ? 'Restez en ligne pour confirmer l’arrivée des invités.' : 'Ajoutez des amis pour reprendre la discussion.')
    : !online ? 'Vos messages resteront en attente jusqu’à la prochaine connexion avec un membre.'
    : !own && !linked(creator) ? 'Vous pouvez échanger entre membres même si le créateur est hors ligne.' : '';
  if ($('#room-note').textContent !== note) {
    update('#room-note',note ? icon('info',15) + '<span>' + note + '</span>' : '');
    // Une notice sur deux lignes peut réduire la hauteur du fil.
    if (pinned) scrollEnd();
    else updateLatest();
  }
  if (modal.open && modal.dataset.panel === 'room-details' && !inactive)
    refreshRoomDetails(r);
}

function home() {
  $('#main').innerHTML = `<div class="home">
    <div class="vignette">${scene}</div>
    <h1>Retrouvez vos amis</h1>
    <p id="home-info"></p>
    <div class="actions">
      <button class="primary" data-action="add">${icon('invite')} Ajouter un ami</button>
      <button class="secondary" data-action="copy-self">${icon('copy',18)} Copier mon identifiant</button>
    </div>
    <div id="pending"></div>
    <div class="note">${icon('lock',15)} Échanges chiffrés de bout en bout avec Iroh</div>
  </div>`;
}


function identity(id) {
  return `<div class="identity"><code>${escapeHtml(id)}</code>
    ${tool('copy-id','copy','Copier cet identifiant')}</div>`;
}
function requestPanel(c) {
  const incoming = c.kind === 'incoming';
  return `<section class="request">
    ${backButton}
    ${avatar(c, false)}
    <h2 dir="auto">${escapeHtml(contactName(c))}</h2>
    <p>${incoming ? 'Vous a envoyé une demande. Vérifiez son identifiant avec cette personne avant de l’accepter.'
      : 'Votre demande est en attente. Laissez Filiroh ouvert sur les deux appareils pour terminer l’ajout.'}</p>
    ${identity(c.id)}
    <div class="actions">
      ${incoming ? `<button class="primary" data-action="accept">${icon('check',18)} Accepter</button>` : ''}
      <button class="secondary" data-action="remove">${incoming ? 'Refuser' : 'Annuler ma demande'}</button>
      ${incoming ? '<button class="danger plain" data-action="block">Bloquer</button>' : ''}
    </div>
  </section>`;
}
function composer(isGroup = false) {
  const prompt = android ? 'Message…' : roomId ? 'Répondre à tout le monde…' : isGroup ? 'Écrire au groupe…' : 'Écrire un message…';
  const transfer = roomId ? 'room-pick' : isGroup ? 'group-pick' : 'pick';
  const submit = isGroup ? 'Vérifier l’envoi' : 'Envoyer';
  return `<div class="composer-wrap">
      <form class="composer" id="compose">
        ${tool(transfer, 'clip', roomId ? 'Partager avec la discussion' : isGroup ? 'Proposer des fichiers au groupe' : 'Proposer des fichiers à cet ami')}
        ${tool('directory-pick','folder','Ajouter un dossier')}
        <textarea rows="1" id="text" maxlength="8000" aria-label="Message" placeholder="${prompt}" ${android ? '' : 'title="Glissez vos fichiers ou dossiers ici. Entrée pour envoyer, Maj + Entrée pour changer de ligne"'}></textarea>
        <small id="count" hidden></small>
        <button type="submit" class="tool primary" aria-label="${submit}" title="${submit}${android ? '' : ' (Entrée)'}" disabled>${icon('send')}</button>
        <div id="drop" hidden>${icon('download',22)} Déposer les fichiers ou dossiers ici</div>
      </form>
    </div>`;
}
function chat(room = null) {
  const details = room ? 'room-details' : 'details';
  $('#main').innerHTML = `<div class="thread ${room ? 'room-thread' : ''}">
    <header>
      ${backButton}
      <button class="partner" data-action="${details}" id="partner"></button>
      ${android || archived(room) ? '' : tool('destination','download','Dossier de téléchargement de la conversation')}
      ${tool('find','search',android ? 'Rechercher dans la conversation' : 'Rechercher dans la conversation (Ctrl+F)')}
      ${tool('files','folder','Fichiers et dossiers partagés')}
      ${room ? tool('room-details','people','Détails et participants') : tool('details','info','Détails du contact')}
    </header>
    <div class="filters" hidden>
      <label class="search">${icon('search',18)}<input type="search" aria-label="Rechercher dans la conversation" id="query" placeholder="${android ? 'Rechercher…' : 'Rechercher dans la conversation'}"></label>
      <button data-action="files" class="chip">${icon('file',16)} Fichiers</button>
      ${tool('close-search','x','Fermer la recherche')}
    </div>
    <div class="scroll">
      <div id="log" tabindex="0" aria-label="Messages"></div>
      <button class="latest" data-action="latest" hidden>${icon('down',18)} Derniers messages</button>
    </div>
    ${room ? '<div id="room-note" role="status"></div>' : ''}
    ${archived(room) ? '' : composer()}
  </div>`;
  $('#log').addEventListener('scroll', updateLatest);
  if (room) $('.room-row.selected')?.scrollIntoView({block:'nearest'});
  if (!$('#text')) return;
  $('#text').value = drafts.get(draftKey()) || '';
  resizeComposer();
  if (!android && !modal.open) $('#text').focus();
}
function updatePartner(c) {
  const route = {direct:android ? 'En direct' : 'Connexion directe', relay:android ? 'Relais Iroh' : 'Via un relais Iroh', offline:'Hors ligne'}[c.route];
  update('#partner', `${avatar(c)}<span><strong dir="auto">${escapeHtml(contactName(c))}</strong>
    <small>${icon('lock',13)} ${route}</small></span>`);
}
function command(action, glyph, label, cls = '') {
  return `<button class="small ${cls}" data-action="${action}">${icon(glyph, 15)} ${label}</button>`;
}
const percentDone = m => m.file.size ? Math.min(100,Math.floor(100 * m.progress / m.file.size)) : 0;
const savedPath = m => android && m.file && !m.mine && m.status === 'done' &&
  typeof m.saved_as === 'string' ? m.saved_as : '';
function attachment(message, readOnly) {
  const {file, mine, status} = message;
  const percent = percentDone(message);
  // Les anciennes réceptions n'ont pas de sous-dossier. Le chemin enregistré
  // reste valable même si le contact change de nom après le transfert.
  const saved = savedPath(message);
  const slash = saved.lastIndexOf('/');
  const senderFolder = slash < 0 ? '' : saved.slice(0, slash);
  const finalName = saved.slice(slash + 1) || file.name;
  let label = '', controls = '';
  switch (status) {
    case 'preparing':
      label = 'Préparation';
      break;
    case 'queued':
      label = 'En attente d’envoi';
      break;
    case 'offered':
      label = mine ? (roomId ? 'Partagé' : 'En attente d’acceptation') : isDirectory(file) ? 'Proposé' : 'Fichier proposé';
      break;
    case 'transferring':
      label = mine ? (message.streams > 1 ? Number(message.streams) + ' envois' : 'Envoi') : 'Réception';
      break;
    case 'paused':
      label = 'En pause';
      break;
    case 'saving':
      label = 'Enregistrement dans Téléchargements/Filiroh…';
      break;
    case 'done':
      label = mine ? 'Envoyé' : 'Reçu';
      if (!mine) {
        if (!android) controls = command('reveal', 'folder', 'Voir dans le dossier');
        else if (isDirectory(file)) controls = command('reveal', 'folder', saved ? 'Copier ailleurs' : 'Enregistrer le dossier');
        else controls = command('save-file', 'download', saved ? 'Copier ailleurs' : 'Enregistrer') +
          command('reveal', 'send', 'Partager');
      }
      break;
    case 'declined':
      label = 'Refusé';
      if (roomId && !mine) controls = command('download','download','Télécharger');
      break;
    case 'cancelled':
      label = 'Annulé';
      break;
    case 'failed':
      label = 'Échec';
      break;
  }
  if (mine) {
    if (['preparing','queued','offered','transferring','paused'].includes(status))
      controls = command('cancel', 'x', roomId && ['offered','transferring'].includes(status) ? 'Arrêter le partage' : 'Annuler');
    if (status === 'failed') controls = command('retry','retry','Réessayer');
  } else if (['offered','failed','paused'].includes(status)) {
    const verb = {offered:'Accepter', paused:'Reprendre', failed:'Réessayer'}[status];
    controls = command('download', 'download', verb, 'primary') + command('decline', 'x', 'Refuser');
  } else if (status === 'transferring') controls = command('cancel','pause','Pause');
  if (readOnly && status !== 'done') {
    controls = '';
    label = 'Partage terminé';
  }
  const active = ['transferring','preparing','paused'].includes(status);
  const location = saved ? [senderFolder, finalName !== file.name ? finalName : '']
    .filter(Boolean).map(part => `/<wbr><bdi>${escapeHtml(part)}</bdi>`).join('') : '';
  const info = `<span>${icon(fileIcon(file),23)}</span>
      <span><strong dir="ltr">${escapeHtml(file.name)}</strong><small>${fileSize(file)} · ${label}${active ? ` · <span class="percent">${percent} %</span>` : ''}<span class="transfer-rate" style="display:block;font-variant-numeric:tabular-nums">${readOnly ? '' : fileRates(message)}</span></small>
        ${saved ? `<small dir="ltr">${icon('folder',14)} Téléchargements/<wbr>Filiroh${location}</small>` : ''}
      </span>`;
  const open = android && !mine && status === 'done';
  return `<div class="file">
    ${open ? `<button type="button" class="file-info" data-action="open-received"
      aria-label="Ouvrir le ${isDirectory(file) ? 'dossier' : 'fichier'} ${escapeHtml(finalName)}${senderFolder ? ' dans ' + escapeHtml(senderFolder) : ''}">${info}${icon('external',18)}</button>`
      : `<div class="file-info">${info}</div>`}
    ${active && !readOnly ? `<progress max="100" value="${percent}" aria-label="${message.streams > 1 ? 'Progression moyenne des envois' : 'Progression'}"></progress>` : ''}
    ${controls ? `<div class="file-actions">${controls}</div>` : ''}
  </div>`;
}
function bubble(m, room, duplicate) {
  const readOnly = archived(room);
  const status = m.mine && !m.file ? {sent:room ? 'Publié dans la discussion' : 'Distribué',failed:'Échec',queued:'En attente'}[m.status] : '';
  const author = room && !m.mine ? {id:m.author, name:m.name} : null;
  return `<article data-id="${escapeHtml(m.id)}" class="message ${m.mine ? 'mine' : ''} ${m.file ? 'with-file' : ''}">
    ${author ? avatar(author,false) : ''}
    <div class="bubble">
      ${author ? `<div class="author" title="${escapeHtml(m.author)}"><bdi>${escapeHtml(contactName(author))}</bdi>${duplicate ? ' · ' + escapeHtml(m.author.slice(0,8)) : ''}${m.author === room.owner ? '<small>Créateur</small>' : ''}</div>` : ''}
      ${m.file ? attachment(m, readOnly) : `<div class="prose" dir="auto">${escapeHtml(m.text)}</div>`}
      ${m.error ? `<small class="failure">${escapeHtml(m.error)}</small>` : ''}
      <div class="receipt">
        ${!readOnly && !m.file && m.mine && m.status === 'failed' ? command('retry','retry','Réessayer') : ''}
        <time>${time(m.ts)}</time>
        ${status ? `<span title="${status}" aria-label="${status}">${icon(m.status === 'sent' ? 'check' : m.status === 'queued' ? 'clock' : 'info',14)}</span>` : ''}
      </div>
    </div>
    ${m.file ? '' : tool('copy-text','copy','Copier le message')}
  </article>`;
}
let pinned = true;
function updateLatest() {
  const log = $('#log');
  if (!log) return;
  pinned = log.scrollHeight - log.scrollTop - log.clientHeight < 70;
  const latest = log.nextElementSibling;
  if (latest.hidden !== pinned) latest.hidden = pinned;
}
function scrollEnd() {
  const log = $('#log');
  if (log) log.scrollTop = log.scrollHeight;
  updateLatest();
}
// Seuls les champs qui modifient une bulle nécessitent un nouveau rendu.
// Une progression en cours actualise le pourcentage et la jauge sur place.
function sameBubble(a,b) {
  return a.ts === b.ts && a.mine === b.mine && a.author === b.author && a.name === b.name &&
    a.status === b.status && a.text === b.text && a.error === b.error && a.streams === b.streams &&
    a.saved_as === b.saved_as && a.file?.name === b.file?.name && a.file?.size === b.file?.size &&
    isDirectory(a.file) === isDirectory(b.file);
}

function copyProgress(target, source) {
  target.progress = source.progress;
  target.bytes_per_second = source.bytes_per_second;
  target.relay_bytes_per_second = source.relay_bytes_per_second;
}
function trackProgress(row, message, progress) {
  const prior = row.message;
  if ((prior.bytes_per_second ?? null) !== (message.bytes_per_second ?? null) ||
      (prior.relay_bytes_per_second ?? null) !== (message.relay_bytes_per_second ?? null) ||
      (prior.progress !== message.progress && percentDone(prior) !== percentDone(message))) progress.push(row);
  copyProgress(prior,message);
}
function setText(node, text) {
  if (!node || node.textContent === text) return false;
  node.textContent = text;
  return true;
}

function visibleAnchor(log, articles, rows) {
  const edge = log.getBoundingClientRect().top;
  let lo = 0, hi = articles.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (articles[mid].node.getBoundingClientRect().bottom < edge) lo = mid + 1;
    else hi = mid;
  }
  for (; lo < articles.length; lo++) {
    const row = articles[lo], target = rows.get(row.message.id);
    if (target) return {target, top:row.node.getBoundingClientRect().top};
  }
}

// Les instantanés suivants peuvent reprendre les mêmes messages. N'indexer
// que ceux consultés pendant une recherche, sans prolonger leur durée de vie.
function matchesQuery(message, room, index) {
  const text = message.file?.name || message.text;
  const saved = savedPath(message);
  let entry = index.get(message);
  if (!entry || entry.text !== text || entry.name !== message.name || entry.saved !== saved) {
    entry = {text, name:message.name, saved, content:normalize(text)};
    if (saved) entry.content += '\n' + normalize('Téléchargements/Filiroh/' + saved);
    index.set(message,entry);
  }
  if (entry.content.includes(query)) return true;
  if (!room) return false;
  entry.author ??= normalize(message.name);
  return entry.author.includes(query);
}

function timeline(forceEnd = false) {
  const log = $('#log');
  if (!log || state.peer !== peer || (state.room || '') !== roomId) return;
  const room = currentRoom();
  const {messages, more} = state;
  if (!query) log.searchIndex = null;
  else log.searchIndex ??= new WeakMap();
  const displayed = !filesOnly && !query ? messages : messages.filter(m =>
    (!filesOnly || m.file) && (!query || matchesQuery(m,room,log.searchIndex)));
  const last = displayed.at(-1);
  const keepEnd = forceEnd || pinned || !log.children.length || (last?.mine && last.id !== lastMessage);
  lastMessage = last?.id;

  // Ce cache appartient au fil affiché. Changer de conversation le libère.
  const prev = log.historyView || {rows:new Map(), articles:[]};
  const today = day(Date.now()), progress = [];
  // Un pseudo peut être partagé par plusieurs participants, ou appartenir à
  // un ancien membre. Les changements de connexion n'affectent pas l'auteur.
  const names = new Map();
  for (const member of room?.members || []) {
    const name = normalize(member.name);
    names.set(name, names.has(name) ? null : member.id);
  }
  const ambiguous = (name, author) => names.has(name) && names.get(name) !== author;
  // Réutiliser l'index pour une simple progression ou un nouveau message,
  // même si le plus ancien message sort de la fenêtre chargée.
  const shift = displayed.length === prev.articles.length && displayed.length > 1 &&
    displayed[0].id === prev.articles[1].message.id ? 1 : 0;
  const count = prev.articles.length - shift;
  const append = displayed.length === count + 1 && !prev.rows.has(last.id);
  const reuse = count > 0 && (append || displayed.length === count) &&
    prev.today === today && prev.more === more && prev.limit === limit &&
    prev.articles.every((row,i) => {
      if (i < shift) return true;
      const m = displayed[i - shift];
      return row.message.id === m.id && sameBubble(row.message,m) && row.duplicate === ambiguous(row.name,m.author);
    });
  if (reuse) {
    for (let i = 0; i < count; i++) {
      if (displayed[i].file) trackProgress(prev.articles[i + shift],displayed[i],progress);
    }
    if (!append) {
      if (progress.length) {
        const anchor = !keepEnd && visibleAnchor(log,prev.articles,prev.rows);
        finishTimeline(log,room,progress,keepEnd,anchor);
      } else if (forceEnd) scrollEnd();
      return;
    }
  }
  const rows = reuse ? prev.rows : new Map(), articles = reuse ? prev.articles : [];
  let anchor;
  if (reuse) {
    if (shift) rows.delete(articles[0].message.id);
    if (!keepEnd) anchor = visibleAnchor(log,articles,rows);
    if (shift) {
      const first = articles.shift(), next = articles[0];
      const key = '#day-' + first.message.id, separator = rows.get(key);
      rows.delete(key);
      if (first.date === next.date) rows.set('#day-' + next.message.id,separator);
      else separator.node.remove();
      first.node.remove();
    }
  }
  const markup = [], fresh = [];
  let reordered = false;
  function create(html, row) {
    markup.push(html);
    fresh.push(row);
    return row;
  }
  function label(key, html) {
    const old = prev.rows.get(key);
    rows.set(key, old?.html === html ? old : create(html,{html}));
  }
  const older = more ? limit >= 2000 ? '<small>Seuls les 2 000 derniers messages sont affichés.</small>'
    : '<button data-action="more" class="plain">Charger les messages précédents</button>' : '';
  if (!reuse) label('#older', `<div class="older">${older}</div>`);
  if (!displayed.length) {
    label('#empty', filesOnly || query ? '<div class="empty-chat">Aucun résultat dans les messages chargés.</div>'
      : archived(room) ? '<div class="empty-chat">Aucun message dans cet historique.</div>'
      : `<div class="empty-chat">${icon('chat',31)}<strong>Commencez la conversation</strong>
          <span>${room ? 'Les messages et les fichiers seront visibles par tous les membres.' : 'Écrivez un message ou joignez un fichier.'}</span></div>`);
  }

  let previousDate = reuse ? articles.at(-1).date : '';
  for (let i = reuse ? count : 0; i < displayed.length; i++) {
    const m = displayed[i];
    const old = prev.rows.get(m.id);
    const date = old?.message.ts === m.ts ? old.date : day(m.ts);
    if (date !== previousDate) {
      label('#day-' + m.id, `<div class="day">${when(m.ts,true)}</div>`);
      previousDate = date;
    }
    const name = room && !m.mine ? (old && old.message.name === m.name ? old.name : normalize(m.name)) : null;
    const duplicate = ambiguous(name,m.author);
    let row = old;
    if (!old || old.duplicate !== duplicate || !sameBubble(old.message,m)) {
      row = create(bubble(m,room,duplicate), {
        message:{...m, file:m.file && {...m.file}}, date, name, duplicate
      });
    } else if (m.file) trackProgress(row,m,progress);
    if (row !== prev.articles[articles.length]) reordered = true;
    rows.set(m.id,row);
    articles.push(row);
  }
  const structure = reordered || fresh.length || rows.size !== prev.rows.size;
  log.historyView = {rows, articles, today, more, limit};
  if (!structure && !progress.length) {
    if (forceEnd) scrollEnd();
    return;
  }
  if (!reuse && !keepEnd) anchor = visibleAnchor(log,prev.articles,rows);
  if (structure) {
    if (fresh.length) {
      const template = document.createElement('template');
      template.innerHTML = markup.join('');
      let node = template.content.firstElementChild;
      for (const row of fresh) {
        row.node = node;
        node = node.nextElementSibling;
      }
      if (reuse || !prev.rows.size) {
        log.append(template.content);
        return finishTimeline(log,room,progress,keepEnd,anchor);
      }
    }
    // Retirer d'abord les anciennes lignes évite de déplacer 1 999 messages
    // et de perdre la sélection quand le premier sort de la fenêtre chargée.
    for (const [key,old] of prev.rows) {
      if (rows.get(key) !== old) old.node.remove();
    }
    let cursor = log.firstElementChild;
    for (const {node} of rows.values()) {
      if (cursor === node) cursor = cursor.nextElementSibling;
      else log.insertBefore(node,cursor);
    }
  }
  finishTimeline(log,room,progress,keepEnd,anchor);
}
function finishTimeline(log, room, progress, keepEnd, anchor) {
  for (const {node,message} of progress) {
    const pct = percentDone(message);
    setText(node.querySelector('.percent'),pct + ' %');
    const bar = node.querySelector('progress');
    if (bar && bar.value !== pct) bar.value = pct;
    setText(node.querySelector('.transfer-rate'),archived(room) ? '' : fileRates(message));
  }
  if (keepEnd) scrollEnd();
  else {
    if (anchor) log.scrollTop += anchor.target.node.getBoundingClientRect().top - anchor.top;
    updateLatest();
  }
}
function resizeComposer() {
  const text = $('#text');
  if (!text) return;
  text.style.height = 'auto';
  const maxHeight = android ? Math.max(24, Math.min(120, window.innerHeight * .24)) : 120;
  text.style.height = Math.min(maxHeight, text.scrollHeight) + 'px';
  $('#compose button[type=submit]').disabled = !text.value.trim() || !!$('#compose [data-action=group-pick]:disabled');
  $('#count').hidden = text.value.length < 7600;
  $('#count').textContent = 8000 - text.value.length;
  if (pinned) scrollEnd();
}
function filters(open, files = false) {
  $('.filters').hidden = !open;
  filesOnly = files;
  $('.chip').classList.toggle('active', files);
  $('header [data-action=files]').classList.toggle('active', files);
  $('header [data-action=find]').classList.toggle('active', open && !files);
  if (!open) {
    $('#query').value = query = '';
    if (!android) $('#text')?.focus();
  } else if (!files) $('#query').focus();
  timeline(true);
}


function showModal(title, body, panel = '') {
  modal.innerHTML = `<div class="dialog-heading">
    <h2 id="modal-title">${title}</h2>${tool('close','x','Fermer')}
  </div>${body}<div id="errors" role="status" aria-live="polite"></div>`;
  modal.dataset.panel = panel;
  // Ne pas masquer les appareils proches ou la liste des membres avec le clavier.
  if (android) modal.querySelector('input[autofocus], textarea[autofocus]')?.removeAttribute('autofocus');
  if (!modal.open) modal.showModal();
  modal.scrollTop = 0;
  modal.querySelector('[autofocus]')?.focus();
}
function share() {
  const {me} = state;
  showModal('Mon identifiant', `<p>Transmettez cet identifiant à vos amis. Ils pourront vous envoyer une demande dans Filiroh.</p>
    ${identity(me.id)}
    <div class="actions"><button class="primary" data-action="copy-self">${icon('copy',17)} Copier mon identifiant</button></div>
    ${me.lan ? `<section class="section"><h4>Sur le même Wi-Fi</h4>
      <p>Si la détection échoue, utilisez ce code qui inclut vos adresses réseau locales.</p>
      <button class="plain" data-action="copy-lan">${icon('wifi',17)} Copier le code Wi-Fi</button></section>` : ''}`, 'share');
}
function addFriend() {
  showModal('Ajouter un ami', `
    <form id="invite">
      <label class="field-label" for="peer-id">Identifiant ou code Wi-Fi de votre ami</label>
      <textarea id="peer-id" rows="3" required maxlength="250" spellcheck="false" autofocus placeholder="Collez son identifiant ici"></textarea>
      <button class="primary wide" type="submit">${icon('invite',18)} Envoyer une demande</button>
    </form>
    <div class="alt">Ou <button class="plain" data-action="share">partagez votre identifiant</button></div>
    <section class="section">
      <h4>${icon('wifi',18)} Sur le réseau local</h4>
      <div id="nearby"></div>
    </section>`, 'add');
  refreshNearby();
}
function refreshNearby() {
  const ids = state.nearby.filter(id => id !== state.me.id && !contact(id));
  update('#nearby', ids.length ? `<p>Vérifiez les identifiants avant d’ajouter un appareil.</p>` + ids.map(id =>
    `<div class="identity"><code>${escapeHtml(id)}</code>
      <button data-action="choose" data-peer="${id}" class="tool" aria-label="Choisir cet appareil" title="Choisir cet appareil">${icon('add')}</button></div>`).join('')
    : `<p>${state.me.mdns ? 'Aucun nouvel appareil détecté. Vérifiez que Filiroh est ouvert sur le même réseau.' : 'Détection indisponible. Demandez à votre ami son code Wi-Fi.'}</p>`);
}
function folderControls(personal) {
  const {me,destination} = state;
  const path = personal ? destination?.path ?? me.downloads : me.downloads;
  const custom = personal ? destination?.custom : me.downloads_custom;
  const reset = personal ? 'Utiliser le dossier par défaut' : 'Rétablir le dossier d’origine';
  return `<p class="path" dir="auto">${escapeHtml(path)}</p>
    ${personal ? `<small>${custom ? 'Dossier propre à cette conversation' : 'Dossier par défaut'}</small>` : ''}
    <div class="actions">
      <button class="secondary" data-action="folder">${icon('folder',17)} Ouvrir</button>
      <button class="primary" data-action="choose-folder">${icon('download',17)} Modifier…</button>
    </div>
    ${custom ? `<button class="plain" data-action="reset-folder">${icon('retry',16)} ${reset}</button>` : ''}`;
}
function destinationDialog() {
  const name = roomId ? currentRoom()?.name : contactName(contact());
  showModal('Dossier de téléchargement', `
    <p>Pour ${roomId ? 'la discussion' : 'la conversation avec'} <strong dir="auto">${escapeHtml(name)}</strong>, Filiroh rangera les prochains fichiers et dossiers dans un sous-dossier au nom de l’expéditeur.</p>
    <div id="folder-controls">${folderControls(true)}</div>
    <p>Les téléchargements en cours ou en pause gardent leur emplacement initial.</p>`, 'destination');
}
// Un accord donné en mode Internet ne vaut jamais pour le réseau local seul.
const startupChecks = {internet:true, local:false};
for (const mode of Object.keys(startupChecks)) {
  try {
    const saved = localStorage.getItem('filiroh.updates.' + mode);
    if (saved !== null) startupChecks[mode] = saved === 'true';
  } catch { /* Conserver les valeurs par défaut si le stockage est inaccessible. */ }
}
const updateMode = () => state.me.internet ? 'internet' : 'local';
let updateStatus = '', checkingUpdates = false, availableRelease = null, dismissedTag = '';
let updateDownload = null, installingUpdate = false, updateError = '';
function updateActions(release) {
  const error = updateError ? `<span class="update-error" role="alert">${escapeHtml(updateError)}</span>` : '';
  if (installingUpdate) return '<span role="status">Préparation de l’installation…</span>';
  if (updateDownload) return `${error}
    <div class="update-meter">
      <progress aria-label="Téléchargement de la mise à jour"></progress>
      <div><small></small>
        <button type="button" class="plain" data-action="cancel-update" ${updateDownload.cancelling ? 'disabled' : ''}>
          ${updateDownload.cancelling ? 'Annulation…' : 'Annuler'}
        </button>
      </div>
    </div>`;
  const size = release.size ? ' · ' + bytes(release.size) : '';
  return `${error}<button type="button" class="primary" ${checkingUpdates ? 'disabled' : ''}
    data-action="${release.ready ? 'install-update' : 'download-update'}">
    ${release.ready ? icon('check',17) + ' Installer…' : icon('download',17) + ' Télécharger' + size}
  </button>`;
}
function showUpdateProgress() {
  if (!updateDownload) return;
  const {downloaded, total} = updateDownload;
  for (const meter of document.querySelectorAll('.update-meter')) {
    const bar = meter.querySelector('progress');
    if (total) {
      bar.max = total;
      bar.value = downloaded;
    }
    meter.querySelector('small').textContent = total && downloaded >= total
      ? 'Vérification…' : bytes(downloaded) + (total ? ' / ' + bytes(total) : '');
  }
}
function showUpdates() {
  const release = availableRelease;
  const actions = release ? updateActions(release) : '';
  const label = release?.ready ? 'prêt à installer' : updateDownload ? 'en téléchargement' : 'disponible';
  update('#update-notice', release && release.tag !== dismissedTag ? `
    <div class="update-heading">
      <strong role="status">Filiroh ${escapeHtml(release.version)} ${label}</strong>
      ${tool('dismiss-release','x','Masquer cette mise à jour')}
    </div>${actions}` : '');
  update('#update-actions', actions);
  showUpdateProgress();
  const status = $('#update-status');
  if (!status) return;
  status.textContent = checkingUpdates ? 'Recherche en cours…' : updateStatus;
  $('[data-action="check-updates"]').disabled = checkingUpdates || !!updateDownload || installingUpdate;
  $('#about [data-action="open-release"]').hidden = !release;
}
async function checkUpdates(manual = false) {
  if (checkingUpdates || updateDownload || installingUpdate) return;
  checkingUpdates = true;
  updateError = '';
  showUpdates();
  try {
    const result = await call('check_updates', {manual, localOptIn:!state.me.internet && startupChecks.local});
    availableRelease = result.status === 'available' ? result : null;
    if (availableRelease) updateStatus = `Filiroh ${result.version} est ${result.ready ? 'prêt à installer' : 'disponible'}.`;
    else if (result.status === 'current') updateStatus = 'Filiroh est à jour.';
    else updateStatus = `Aucune version stable pour ${android ? 'Android' : 'Windows'} sur GitHub.`;
  } catch (error) {
    // Un échec au démarrage reste consultable dans « À propos ».
    updateStatus = error.message || 'Impossible de joindre GitHub.';
  } finally {
    checkingUpdates = false;
    showUpdates();
  }
}
async function downloadUpdate() {
  const release = availableRelease;
  if (!release || release.ready || checkingUpdates || updateDownload || installingUpdate) return;
  const {tag, version} = release;
  const job = updateDownload = {downloaded:0, total:release.size, cancelling:false};
  updateStatus = `Téléchargement de Filiroh ${version}`;
  updateError = dismissedTag = '';
  showUpdates();
  // Ne pas reconstruire les boutons (ni perdre le focus) à chaque paquet.
  let timer;
  const poll = async () => {
    if (job !== updateDownload) return;
    if (!job.cancelling && !document.hidden) {
      try {
        const progress = await call('update_progress', {tag});
        if (job !== updateDownload) return;
        job.downloaded = progress.downloaded;
        job.total = progress.total || job.total;
        showUpdateProgress();
      } catch { /* La commande de téléchargement fournit le résultat définitif. */ }
    }
    if (job === updateDownload) timer = setTimeout(poll, 450);
  };
  timer = setTimeout(poll, 250);
  try {
    await call('download_update', {tag});
    release.ready = true;
    updateStatus = `Filiroh ${version} est prêt à installer.`;
  } catch (error) {
    updateStatus = job.cancelling ? `Téléchargement de Filiroh ${version} annulé.` : `Filiroh ${version} est disponible.`;
    if (!job.cancelling) updateError = error.message || 'Échec du téléchargement. Réessayez.';
  } finally {
    clearTimeout(timer);
    updateDownload = null;
    showUpdates();
  }
}
async function cancelUpdate() {
  const job = updateDownload;
  if (!job || job.cancelling) return;
  job.cancelling = true;
  showUpdates();
  try { await call('cancel_update', {tag:availableRelease.tag}); }
  catch (error) {
    if (job !== updateDownload) return;
    job.cancelling = false;
    updateError = error.message;
    showUpdates();
  }
}
function confirmInstallation() {
  if (!availableRelease?.ready || checkingUpdates || installingUpdate) return;
  const form = modal.open && $('#profile');
  if (form && (form.photo !== undefined || form.choosingPhoto || form.dataset.busy ||
      form.elements.name.value !== state.me.name || form.elements.internet.value !== String(state.me.internet))) {
    return toast('Enregistrez vos modifications de profil avant l’installation.', true);
  }
  const unsent = [...drafts.values()].some(text => text.trim());
  showModal(`Installer Filiroh ${escapeHtml(availableRelease.version)} ?`, `
    <p>${android
      ? 'Android vous demandera de confirmer la mise à jour. Si nécessaire, autorisez les installations depuis Filiroh dans les réglages, puis revenez ici.'
      : 'Filiroh va se fermer et redémarrer avec votre profil actuel.'}</p>
    ${unsent ? `<label class="startup-check">
      <input type="checkbox" id="discard-drafts">
      <span>Installer maintenant et abandonner mes brouillons non envoyés.</span>
    </label>` : ''}
    <div class="actions">
      <button type="button" class="secondary" data-action="close" autofocus>Plus tard</button>
      <button type="button" class="primary" data-action="confirm-install" ${unsent ? 'disabled' : ''}>
        ${android ? 'Continuer sur Android' : 'Installer et redémarrer'}
      </button>
    </div>`, 'install-update');
}
async function installUpdate() {
  const release = availableRelease;
  if (!release?.ready || installingUpdate || !modal.open || modal.dataset.panel !== 'install-update'
      || $('#discard-drafts')?.checked === false) return;
  installingUpdate = true;
  updateError = '';
  const button = $('[data-action="confirm-install"]');
  const caption = button.textContent;
  button.textContent = 'Préparation…';
  for (const control of modal.querySelectorAll('button, input')) control.disabled = true;
  showUpdates();
  try {
    await call('install_update', {tag:release.tag});
    if (android) updateStatus = 'Confirmez l’installation dans Android. Si vous avez annulé, vous pouvez réessayer.';
    if (modal.dataset.panel === 'install-update') modal.close();
  } catch (error) {
    updateError = error.message || 'Installation impossible. Réessayez.';
    if (updateError.startsWith('Mise à jour à retélécharger.')) {
      release.ready = false;
      updateStatus = `Filiroh ${release.version} est disponible.`;
    }
    if (modal.open && modal.dataset.panel === 'install-update') {
      if (!release.ready) modal.close();
      else report(error);
    }
    dismissedTag = '';
  } finally {
    installingUpdate = false;
    if (button.isConnected) {
      button.textContent = caption;
      for (const control of modal.querySelectorAll('button, input')) control.disabled = false;
    }
    showUpdates();
  }
}
function about(version) {
  return `<section id="about" aria-labelledby="about-title" hidden>
    <div class="about-brand">
      <div>
        <h3 id="about-title" class="wordmark">${brand}</h3>
        ${version ? `<small>Version ${escapeHtml(version)}</small>` : ''}
      </div>
      <div class="vignette">${scene}</div>
    </div>
    <div class="update-check">
      <h4>Mises à jour</h4>
      <label class="startup-check">
        <input type="checkbox" id="startup-check" ${startupChecks[updateMode()] ? 'checked' : ''}>
        <span>Vérifier sur GitHub au démarrage
          <small>${state.me.internet ? 'Pour le mode « Réseau local et Internet ».' : 'Autoriser une connexion à GitHub en mode local. Les échanges restent sur le réseau local.'}</small>
        </span>
      </label>
      <p id="update-status" role="status"></p>
      <div id="update-actions"></div>
      <div>
        <button type="button" class="secondary" data-action="check-updates">${icon('retry',17)} Vérifier sur GitHub</button>
        <button type="button" class="plain" data-action="open-release" hidden>Notes de version ${icon('external',16)}</button>
      </div>
    </div>
    <p>Filiroh relie vos appareils en Wi-Fi ou par Internet pour échanger des messages, des fichiers et des dossiers.</p>
    <p class="private-note">${icon('lock',16)} <span>Iroh chiffre les connexions entre appareils, même lorsqu’elles passent par un relais.</span></p>
    <div class="shortcut">Rechercher un ami ou un groupe <kbd>Ctrl + K</kbd></div>
    <div class="shortcut">Rechercher dans la conversation <kbd>Ctrl + F</kbd></div>
  </section>`;
}
function settings() {
  const {me, contacts} = state;
  const blocked = contacts.filter(c => c.kind === 'blocked');
  showModal('Mon profil', `<div class="profile-tools">
      ${FilirohThemes.button()}
      <button type="button" class="secondary" data-action="about" aria-expanded="false" aria-controls="about">${icon('info',18)} À propos</button>
    </div>
    ${about(me.version)}
    ${profileForm(false)}
    <section class="section">
      <h4>État du réseau</h4>
      <div id="network"></div>
    </section>
    ${android ? `<section class="section">
      <h4>Fichiers reçus</h4>
      <p>Touchez « Accepter » pour recevoir un fichier ou un dossier. Dans <strong>Téléchargements/Filiroh</strong>, chaque expéditeur a son sous-dossier, même en discussion de groupe.</p>
      <p>Si l’enregistrement échoue, un message apparaît dans la conversation. Pour les anciennes réceptions conservées uniquement dans Filiroh, touchez « Enregistrer » ou « Enregistrer le dossier » avant de désinstaller l’application.</p>
    </section>` : `<section class="section">
      <h4>Dossier de téléchargement par défaut</h4>
      <p>Filiroh crée un sous-dossier par expéditeur, y compris pour les discussions de groupe.</p>
      <div id="folder-controls">${folderControls(false)}</div>
    </section>`}
    ${blocked.length ? `<section class="section">
      <h4>Contacts bloqués</h4>${blocked.map(c => `<div class="blocked">
        <span><strong dir="auto">${escapeHtml(contactName(c))}</strong><small>${shortId(c.id)}</small></span>
        <button data-action="remove" data-peer="${c.id}" class="plain">Débloquer</button></div>`).join('')}
    </section>` : ''}`, 'settings');
  showUpdates();
  refreshNetwork();
}
function refreshNetwork() {
  const {me} = state;
  update('#network', `<p>Détection locale ${me.mdns ? 'active' : 'indisponible'} · ${!me.internet ? 'Internet désactivé' : me.relay ? 'Relais Iroh connecté' : 'Relais Iroh non connecté'}</p>`);
}
function details() {
  const c = contact();
  showModal('Détails du contact', `
    <div class="person">${avatar(c)}<strong dir="auto">${escapeHtml(contactName(c))}</strong></div>
    <p>Comparez cet identifiant avec celui affiché sur l’appareil de votre ami.</p>
    ${identity(c.id)}
    <div class="section management">
      <button class="plain" data-action="block">${icon('block',18)} Bloquer ce contact</button>
      <button class="plain danger" data-action="remove">${icon('trash',18)} Supprimer le contact et l’historique</button>
    </div>`, 'details');
}
function confirmContact(action, id) {
  const c = contact(id);
  const deleting = 'Cette action efface le contact et son historique sur cet appareil. Les fichiers déjà reçus sont conservés.';
  const [label, warning] = action === 'block'
    ? ['Bloquer', 'Les échanges et les transferts avec cette personne seront interrompus. Votre historique restera sur cet appareil.']
    : ({
      incoming:['Refuser la demande', 'Cette demande sera retirée de votre liste.'],
      outgoing:['Annuler la demande', 'La demande et le contact seront retirés de cet appareil.'],
      friend:['Supprimer', deleting],
      blocked:['Débloquer', 'Le déblocage supprime aussi l’historique local. Les fichiers reçus sont conservés. Une nouvelle demande sera nécessaire pour discuter.'],
    })[c.kind];
  showModal(label + ' ?', `
    <div class="person">${avatar(c, false)}<strong dir="auto">${escapeHtml(contactName(c))}</strong></div>
    <p>${warning}</p>
    <div class="actions">
      <button class="secondary" data-action="close" autofocus>Retour</button>
      <button class="destructive" data-action="confirm-${action}" data-peer="${c.id}">${label}</button>
    </div>`);
}
window.dragging = active => {
  if ($('#drop')) $('#drop').hidden = !active || modal.open;
};
function fileList(paths, directories) {
  const note = directories.some(Boolean)
    ? `<p class="room-tip">Un message par dossier, sous-dossiers et fichiers masqués inclus. La réception nécessite Filiroh 0.6 ou plus récent.</p>
       <p>${android ? 'Filiroh copie votre sélection dans son espace privé. Gardez l’application ouverte pendant le transfert.' : 'Gardez Filiroh ouvert et conservez les dossiers et leur contenu intacts jusqu’à la fin des téléchargements.'}</p>` : '';
  return `<ul class="file-list">${paths.map((path,i) => {
    const name = path.split(/[\\/]/).pop();
    return `<li>${icon(directories[i] ? 'folder' : 'file',18)} <bdi>${escapeHtml(name)}</bdi></li>`;
  }).join('')}</ul>${note}`;
}
async function sendSelection(cmd, fields) {
  if (!fields.paths) return call(cmd, fields);
  const submit = modal.querySelector('.actions .primary');
  if (submit) {
    submit.disabled = true;
    submit.textContent = 'Préparation…';
  }
  const status = document.createElement('p');
  status.setAttribute('role','status');
  status.textContent = 'Préparation de l’envoi. Gardez Filiroh ouvert jusqu’à la fin de l’opération.';
  $('#errors')?.append(status);
  try { return await call(cmd, fields); }
  finally { status.remove(); }
}
window.onFiles = (paths, directories = []) => {
  window.dragging(false);
  if (!state?.me.name || (!groupId && contact()?.kind !== 'friend' && !canPost(currentRoom())) || modal.open) {
    toast('Ouvrez une conversation ou un groupe avant de déposer des fichiers ou dossiers.', true);
    return;
  }
  if (!paths?.length || paths.length > 32) return toast('Choisissez de 1 à 32 fichiers ou dossiers.', true);
  if (groupId) return reviewBroadcast({paths}, directories);
  if (roomId) {
    const r = currentRoom();
    dropped = {room:roomId, paths};
    showModal('Partager avec la discussion ?', `
      <p>Tous les membres de <strong dir="auto">${escapeHtml(r.name)}</strong> pourront télécharger cette sélection, y compris les invités une fois admis.${directories.some(Boolean) ? '' : android ? ' Gardez Filiroh ouvert pendant le transfert.' : ' Gardez Filiroh ouvert et les originaux à leur emplacement pour permettre les téléchargements.'}</p>
      ${fileList(paths, directories)}
      <div class="actions">
        <button class="secondary" data-action="close">Annuler</button>
        <button class="primary" data-action="room-offer">${icon('send',17)} Partager</button>
      </div>`, 'room-offer');
    return;
  }
  dropped = {peer, paths};
  showModal(directories.some(Boolean) ? 'Confirmer l’envoi ?' : 'Proposer les fichiers ?', `<p>Envoyer à <strong dir="auto">${escapeHtml(contactName(contact()))}</strong></p>
    ${fileList(paths, directories)}
    <div class="actions">
      <button class="secondary" data-action="close">Annuler</button>
      <button class="primary" data-action="offer">${icon('send',17)} Envoyer</button>
    </div>`, 'offer');
};
modal.addEventListener('close', () => { if (!modal.open) dropped = confirmation = null; });
modal.addEventListener('click', event => {
  if (event.target !== modal) return;
  const {top, left, bottom, right} = modal.getBoundingClientRect();
  if (event.clientX < left || event.clientX > right || event.clientY < top || event.clientY > bottom) modal.close();
});

function select(id) {
  if (modal.open) modal.close();
  if (!groupId && !roomId && id === peer && $('#text')) { $('#text').focus(); return; }
  groupId = roomId = '';
  peer = id;
  limit = 100;
  lastMessage = lastRead = query = '';
  filesOnly = false;
  sidebar();
  loadSelection();
}
function markRead() {
  const c = roomId ? currentRoom() : contact();
  if (!c?.unread) { lastRead = ''; return; }
  if ((!roomId && c.kind !== 'friend') || modal.open || document.hidden || !document.hasFocus() || !$('.filters')?.hidden || !$('.latest')?.hidden) return;
  const stamp = draftKey() + c.unread + c.ts;
  if (lastRead === stamp) return;
  lastRead = stamp;
  const action = roomId ? call('room_read',{room:roomId}) : call('read',{peer});
  action.catch(() => { lastRead = ''; });
}
function render() {
  if (!state.me.name) {
    if (!$('.welcome')) welcome();
    return;
  }
  if (!$('.shell')) shell();
  if (!updateStatus && !checkingUpdates && startupChecks[updateMode()]) checkUpdates();
  indexGroups();
  if (groupId && !groupsById.has(groupId)) groupId = '';
  const room = currentRoom();
  if (roomId && !room) roomId = '';
  const c = contact();
  if (peer && (!c || c.kind === 'blocked')) peer = '';
  updatePane();
  sidebar();
  const main = $('#main');
  const view = room ? 'room-' + room.id + room.kind : groupId ? 'group-' + groupId : peer ? peer + c.kind : 'home';
  if (main.dataset.view !== view || main.firstElementChild?.classList.contains('loading')) {
    if (modal.open && (modal.dataset.panel.startsWith('room-') || ['destination','offer'].includes(modal.dataset.panel))) modal.close();
    main.dataset.view = view;
    if (room?.kind === 'invited') main.innerHTML = '<section class="room-invite"></section>';
    else if (room) chat(room);
    else if (groupId) showGroup();
    else if (!peer) home();
    else if (c.kind === 'friend') chat();
    else main.innerHTML = requestPanel(c);
  }
  if (room?.kind === 'invited') roomInvite(room);
  else if (room) {
    updateRoom(room);
    timeline();
    markRead();
  }
  else if (groupId) updateGroup();
  else if (!peer) {
    update('#home-info', 'Échangez vos identifiants pour discuter et vous envoyer des fichiers ' +
      (state.me.internet ? 'en Wi-Fi ou à distance.' : 'sur le même réseau local.'));
    const incoming = state.contacts.filter(c => c.kind === 'incoming');
    update('#pending', incoming.length ? `<button class="plain" data-action="select" data-peer="${incoming[0].id}">Voir les demandes reçues (${incoming.length}) ${icon('arrow',17)}</button>` : '');
  } else if (c.kind === 'friend') {
    updatePartner(c);
    timeline();
    markRead();
  }
  if (modal.open && modal.dataset.panel === 'add') refreshNearby();
  if (modal.open && modal.dataset.panel === 'settings') refreshNetwork();
  if (modal.open && $('#folder-controls')) update('#folder-controls', folderControls(modal.dataset.panel === 'destination'));
}

// Une action locale en attente garde la priorité sur le sondage.
let busy = false, pending = false, lastError = '', lastView, draftsDirty = false;
let pollTimer, pollDelay, unreadRevision = '';
function scheduleRefresh() {
  const active = m => m.status === 'transferring' || m.relay_bytes_per_second != null;
  const paused = (android && document.hidden) || (state && !state.me.name);
  const visibleTransfer = !document.hidden && (state?.messages?.some(active) ||
    state?.broadcasts?.some(batch => batch.deliveries.some(active)));
  const delay = paused ? 0 : visibleTransfer ? 300 : 1000;
  if (delay === pollDelay) return;
  clearInterval(pollTimer);
  if (delay) pollTimer = setInterval(() => refresh(true), delay);
  pollDelay = delay;
}
function sameView(view) {
  return view?.peer === peer && view.group === groupId && view.room === roomId && view.limit === limit;
}
// Les indices sont ceux de la réponse complète, avant filtrage du fil et
// inversion des envois. Valider tout le lot avant de modifier la vue en place.
function applyTransfers(changes) {
  if (!Array.isArray(changes)) return false;
  if (!changes.length) return true;
  for (const change of changes) {
    if (!Number.isSafeInteger(change?.index)) return false;
    const {index,delivery} = change;
    if (delivery == null) {
      if (!state.messages?.[index]?.file) return false;
    } else {
      const batch = state.broadcasts?.[index];
      if (!Number.isSafeInteger(delivery) || !batch?.file || !batch.deliveries?.[delivery]) return false;
    }
  }

  const log = $('#log'), view = log?.historyView, progress = [];
  const history = $('#history'), totals = new Set();
  let relayChanged = false;
  for (const change of changes) {
    const {index,delivery} = change;
    if (delivery == null) {
      const message = state.messages[index];
      if ((message.relay_bytes_per_second == null) !== (change.relay_bytes_per_second == null)) relayChanged = true;
      copyProgress(message,change);
      const row = view?.rows.get(message.id);
      if (row) trackProgress(row,message,progress);
    } else {
      const batch = state.broadcasts[index], target = batch.deliveries[delivery];
      if ((target.bytes_per_second ?? null) !== (change.bytes_per_second ?? null)) totals.add(index);
      copyProgress(target,change);
      // L'en-tête occupe la première ligne, puis viennent les envois du plus récent au plus ancien.
      const card = history?.children[state.broadcasts.length - index];
      const line = card?.querySelector('.delivery-list')?.children[delivery];
      if (line && setText(line.querySelector('small'),deliveryStatus(target,batch.file))) history.cache = null;
    }
  }
  for (const index of totals) {
    const card = history?.children[state.broadcasts.length - index];
    if (card && setText(card.querySelector('.broadcast-rate'),broadcastRate(state.broadcasts[index]))) history.cache = null;
  }
  if (progress.length) {
    const anchor = !pinned && visibleAnchor(log,view.articles,view.rows);
    finishTimeline(log,currentRoom(),progress,pinned,anchor);
  }
  if (relayChanged) scheduleRefresh();
  return true;
}
// Les discussions peuvent être réordonnées à chaque message reçu.
function restoreMembers(result, since) {
  let previous;
  for (const room of result.rooms || []) {
    if (Array.isArray(room.members)) continue;
    if (!since || since !== state?.revision || !Array.isArray(state.rooms)) return false;
    previous ??= new Map(state.rooms.map(r => [r.id, r.members]));
    room.members = previous.get(room.id);
    if (!Array.isArray(room.members)) return false;
  }
  return true;
}
// Le moteur peut omettre un préfixe intact de la nouvelle fenêtre. Un ajout
// au bout d'un fil plein en décale le début dans l'ancien tableau (from > 0).
function restoreHistory(result, view, since) {
  if (result.reuse == null) return true;
  const {from, count} = result.reuse;
  const old = state?.messages;
  if (!since || since !== state?.revision || !sameView(lastView) ||
      (!view.peer && !view.room) || state.peer !== view.peer || (state.room || '') !== view.room ||
      result.peer !== view.peer || (result.room || '') !== view.room || result.group ||
      !Array.isArray(old) || !Array.isArray(result.messages) ||
      !Number.isSafeInteger(from) || from < 0 || !Number.isSafeInteger(count) || count < 0 ||
      from + count > old.length || count + result.messages.length > view.limit) return false;
  result.messages = old.slice(from, from + count).concat(result.messages);
  return true;
}
async function refresh(poll = false, allowRevision = poll) {
  if (busy) {
    if (!poll) pending = true;
    return;
  }
  busy = true;
  do {
    pending = false;
    if (poll && document.hidden) {
      // Le moteur actualise le titre et la barre des tâches de Windows.
      // Un moteur plus ancien reçoit une requête d'accueil sans discussion.
      if (android) break;
      try {
        const home = await call('state', {unreadOnly:true,peer:'',group:'',room:'',limit:1,since:unreadRevision,progressOnly:true});
        unreadRevision = home.revision || '';
      } catch { unreadRevision = ''; }
      if (!document.hidden) pending = true;
      poll = false;
      continue;
    }
    const view = {peer, group:groupId, room:roomId, limit};
    const today = day(Date.now());
    const since = allowRevision && sameView(lastView) && lastView.day === today ? state?.revision || '' : '';
    poll = allowRevision = false;
    try {
      const result = await call('state', {...view, since, progressOnly:true, historyDelta:true, rosterDelta:true});
      if (!sameView(view)) continue;
      if (result.unchanged || result.transfers != null) {
        if (result.transfers != null) {
          if (!since) throw new Error('État complet de la conversation manquant.');
          if (!applyTransfers(result.transfers)) {
            lastView = null;
            pending = true;
            continue;
          }
          state.revision = result.revision;
        }
        // Un brouillon ou la lecture après défilement ne change pas encore
        // la révision distante. Tenir compte du passage à minuit en vol.
        if (today !== day(Date.now())) render();
        else {
          if (draftsDirty) sidebar();
          if ($('#log')) markRead();
        }
      } else {
        if (!restoreMembers(result,since) || !restoreHistory(result,view,since)) {
          if (!since) throw new Error('Historique incomplet.');
          lastView = null;
          pending = true;
          continue;
        }
        state = result;
        refreshPhotos();
        render();
        scheduleRefresh();
        lastView = {...view, day:today};
      }
      lastError = '';
    } catch (error) {
      lastView = null;
      if (!state) app.innerHTML = `<div class="loading">${escapeHtml(error.message)}</div>`;
      else if (lastError !== error.message) report(error);
      lastError = error.message;
    }
  } while (pending);
  busy = false;
}


async function copy(text) {
  await call('copy', {text});
  toast('Copié dans le presse-papiers.');
}
async function handleButton(button) {
  const action = button.dataset.action;
  const target = button.dataset.peer || peer;
  const group = button.dataset.group || groupId;
  const room = button.dataset.room || roomId;
  const id = button.closest('[data-id]')?.dataset.id;
  switch (action) {
    case 'close': return modal.close();
    case 'home': return select('');
    case 'share': return share();
    case 'add': return addFriend();
    case 'settings': return settings();
    case 'check-updates': return checkUpdates(true);
    case 'download-update': return downloadUpdate();
    case 'cancel-update': return cancelUpdate();
    case 'install-update': return confirmInstallation();
    case 'confirm-install': return installUpdate();
    case 'open-release':
      if (availableRelease) return call('open_release', {tag:availableRelease.tag});
      return;
    case 'dismiss-release':
      dismissedTag = availableRelease.tag;
      showUpdates();
      return;
    case 'about': {
      const panel = $('#about');
      panel.hidden = !panel.hidden;
      button.setAttribute('aria-expanded', String(!panel.hidden));
      return;
    }
    case 'choose-photo': case 'remove-photo': return editPhoto(button.form, action === 'remove-photo');
    case 'destination': return destinationDialog();
    case 'folder': case 'choose-folder': case 'reset-folder': {
      const personal = modal.dataset.panel === 'destination';
      const scope = personal ? {peer,room:roomId} : {};
      if (action === 'folder') return call('folder',scope);
      if (action === 'choose-folder') {
        if (!await call('choose_folder',scope)) return;
      } else {
        await call('reset_folder',scope);
      }
      toast('Dossier de téléchargement mis à jour.');
      break;
    }
    case 'theme': return FilirohThemes.open();
    case 'details': return details();
    case 'select': return select(target);
    case 'select-room': return selectRoom(room);
    case 'new-room': return editRoom();
    case 'room-from-group': return editRoom(null,groupsById.get(groupId));
    case 'room-details': return roomDetails();
    case 'edit-room': return editRoom(currentRoom());
    case 'room-accept': await call('room_accept',{room}); break;
    case 'room-leave': return confirmRoom(false);
    case 'room-delete': return confirmRoom(true);
    case 'confirm-room-delete': case 'confirm-room-leave': {
      const deleting = action === 'confirm-room-delete';
      await call(deleting ? 'room_delete' : 'room_leave',{room});
      drafts.delete('room-' + room);
      if (room === roomId) select('');
      break;
    }
    case 'directory-pick': {
      const key = draftKey();
      const paths = await call('directory_pick');
      if (paths?.length && key === draftKey()) window.onFiles(paths,paths.map(() => true));
      return;
    }
    case 'room-pick': {
      const paths = await call('group_pick');
      if (room === roomId && paths?.length) window.onFiles(paths);
      return;
    }
    case 'room-offer': {
      if (dropped?.room !== roomId || !canPost(currentRoom())) return modal.close();
      const files = dropped;
      try { await sendSelection('room_send', files); }
      finally { if (dropped === files) modal.close(); }
      break;
    }
    case 'copy-member': return copy(target);
    case 'toggle-section': {
      const {section} = button.dataset;
      if (foldedSections.has(section)) foldedSections.delete(section);
      else foldedSections.add(section);
      return sidebar();
    }
    case 'toggle-group':
      if (folded.has(group)) folded.delete(group); else folded.add(group);
      return sidebar();
    case 'select-group': return selectGroup(group);
    case 'new-group': return editGroup();
    case 'new-child': return editGroup(null,groupId);
    case 'edit-group': return editGroup(groupsById.get(groupId));
    case 'delete-group': return confirmGroupDelete();
    case 'confirm-group-delete': {
      const parent = groupsById.get(group)?.parent;
      const removed = treeRows().filter(g => ancestry(g.id).some(a => a.id === group));
      await call('group_delete',{group});
      for (const g of removed) { drafts.delete('group-' + g.id); folded.delete(g.id); }
      if (groupId === group) parent ? selectGroup(parent) : select('');
      break;
    }
    case 'check-all': {
      const items = [...modal.querySelectorAll('.person-list label:not([hidden]) input')];
      const checked = !items.every(c => c.checked);
      for (const item of items) item.checked = checked;
      return updateChecked();
    }
    case 'show-deliveries': {
      const batch = button.dataset.batch;
      if (openBatches.has(batch)) openBatches.delete(batch); else openBatches.add(batch);
      return updateHistory();
    }
    case 'group-pick': {
      const paths = await call('group_pick');
      if (group === groupId && paths?.length) window.onFiles(paths);
      return;
    }
    case 'copy-self': return copy(state.me.id);
    case 'copy-lan': return copy(state.me.lan);
    case 'copy-id': return copy(button.closest('.identity').querySelector('code').textContent);
    case 'copy-text': return copy(button.closest('article').querySelector('.prose').textContent);
    case 'choose':
      $('#peer-id').value = target;
      $('#peer-id').focus();
      return;
    case 'remove': case 'block': return confirmContact(action, target);
    case 'confirm-remove': case 'confirm-block': {
      await call(action.slice(8), {peer:target});
      drafts.delete(target);
      modal.close();
      if (target === peer) select('');
      break;
    }
    case 'accept': case 'pick': await call(action, {peer}); break;
    case 'offer': {
      if (dropped?.peer !== peer || !peer) return modal.close();
      const files = dropped;
      try { await sendSelection('offer',files); }
      finally { if (dropped === files) modal.close(); }
      break;
    }
    case 'find': return filters(true);
    case 'files':
      if (button.closest('header') && filesOnly && !query) return filters(false);
      return filters(true, !filesOnly);
    case 'close-search': return filters(false);
    case 'more': limit = Math.min(2000, limit + 200); break;
    case 'latest': return scrollEnd();
    case 'open-received':
      if (android) await call(room ? 'room_reveal' : 'reveal', {peer,room,id,open:true});
      return;
    case 'save-file':
      if (android) await call(room ? 'room_reveal' : 'reveal', {peer,room,id,save:true});
      return;
    case 'download': case 'decline': case 'cancel': case 'retry': case 'reveal':
      if (room) await call('room_' + action, {room,id});
      else await call(action, {peer,id});
      if (action === 'reveal') return;
      break;
  }
  refresh();
}
document.addEventListener('click', async event => {
  const button = event.target.closest('button[data-action]');
  if (!button || button.dataset.busy) return;
  button.dataset.busy = '1';
  try { await handleButton(button); }
  catch (error) { report(error); }
  finally { delete button.dataset.busy; }
});
document.addEventListener('submit', async event => {
  event.preventDefault();
  const form = event.target;
  if (form.dataset.busy) return;
  form.dataset.busy = '1';
  try {
    if (form.id === 'profile') {
      if (form.choosingPhoto) return;
      const name = $('#name').value.trim();
      if (!name) return toast('Indiquez votre pseudo.', true);
      const internet = form.elements.internet.value === 'true';
      await call('profile', {name, internet, photo:form.photo});
      if (modal.open && modal.contains(form)) { modal.close(); toast('Profil enregistré.'); }
    } else if (form.id === 'invite') {
      const id = $('#peer-id').value.trim();
      if (!id) return toast('Collez un identifiant ou un code Wi-Fi.', true);
      const invited = await call('invite', {peer:id});
      $('#search').value = '';
      select(invited);
    } else if (form.id === 'group-editor') {
      await submitGroup(form);
    } else if (form.id === 'room-editor') {
      await submitRoom(form);
    } else if (form.id === 'broadcast-confirm') {
      await submitBroadcast(form);
    } else if (form.id === 'compose') {
      const area = $('#text'), value = area.value, key = draftKey();
      if (!value.trim()) return;
      if (groupId) return reviewBroadcast({text:value.trim()});
      if (roomId) await call('room_send',{room:roomId,text:value.trim()});
      else await call('send', {peer, text:value.trim()});
      if (drafts.get(key) === value) drafts.delete(key);
      if (draftKey() === key && $('#text') === area) {
        if (area.value === value) area.value = '';
        if (!$('.filters').hidden) filters(false);
        resizeComposer();
        area.focus();
      }
    }
    refresh(false, form.id === 'compose');
  } catch (error) { report(error); }
  finally { delete form.dataset.busy; }
});
document.addEventListener('input', ({target}) => {
  if (target.id === 'discard-drafts') $('[data-action="confirm-install"]').disabled = !target.checked;
  if (target.id === 'startup-check') {
    const mode = updateMode();
    try {
      localStorage.setItem('filiroh.updates.' + mode, String(target.checked));
      startupChecks[mode] = target.checked;
      if (target.checked && !updateStatus) checkUpdates();
    } catch {
      target.checked = startupChecks[mode];
      toast('Impossible de mémoriser ce réglage sur cet appareil.', true);
    }
  }
  if (target.id === 'name') update('#photo-initials',profileInitials(target.value));
  if (target.id === 'recursive') { withChildren = target.checked; updateGroup(); }
  if (target.name === 'member') updateChecked();
  if (target.id === 'search-people') {
    const term = normalize(target.value.trim());
    for (const label of modal.querySelectorAll('.person-list label')) {
      label.hidden = !normalize(label.querySelector('strong').textContent).includes(term)
        && !label.querySelector('input').value.includes(term);
    }
    updateChecked();
  }
  if (target.id === 'search') sidebar();
  if (target.id === 'text') {
    drafts.set(draftKey(), target.value);
    draftsDirty = true;
    resizeComposer();
  }
  if (target.id === 'query') {
    query = normalize(target.value.trim());
    timeline(true);
  }
});
document.addEventListener('keydown', event => {
  if (event.isComposing || modal.open) return;
  if (!android && event.target.id === 'text' && event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    $('#compose').requestSubmit();
  } else if (event.ctrlKey && event.key.toLowerCase() === 'k' && $('#search')) {
    event.preventDefault();
    $('#search').focus();
  } else if (event.ctrlKey && event.key.toLowerCase() === 'f' && $('#log')) {
    event.preventDefault();
    filters(true);
  } else if (event.key === 'Escape' && $('.filters') && !$('.filters').hidden) filters(false);
});
function refreshVisible() {
  if (!document.hidden) refresh(true);
}
window.addEventListener('focus', refreshVisible);
document.addEventListener('visibilitychange', () => {
  scheduleRefresh();
  refreshVisible();
});
window.addEventListener('resize', () => {
  if (android) resizeComposer();
  pinned ? scrollEnd() : updateLatest();
});
refresh();
scheduleRefresh();

