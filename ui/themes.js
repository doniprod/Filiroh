'use strict';

// La WebView de chaque profil a son propre stockage. Appliquer le thème
// avant la première peinture évite un fond blanc au démarrage en mode sombre.
const FilirohThemes = (() => {
  const key = 'filiroh.theme';
  const palettes = [
    {id:'lagon',    name:'Lagon',    tone:'light'},
    {id:'rivage',   name:'Rivage',   tone:'light'},
    {id:'lavande',  name:'Lavande',  tone:'light'},
    {id:'verger',   name:'Verger',   tone:'light'},
    {id:'argile',   name:'Argile',   tone:'light'},
    {id:'minuit',   name:'Minuit',   tone:'dark'},
    {id:'boreale',  name:'Boréale',  tone:'dark'},
    {id:'prune',    name:'Prune',    tone:'dark'},
    {id:'ambre',    name:'Ambre',    tone:'dark'},
    {id:'graphite', name:'Graphite', tone:'dark'},
  ];
  const paletteFor = id => palettes.find(p => p.id === id) || palettes[0];
  const glyph = path => `<svg width="20" height="20" fill="none" stroke="currentColor"
    stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" viewBox="0 0 24 24"
    aria-hidden="true"><path d="${path}"/></svg>`;
  const light = glyph('M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5');
  const dark = glyph('M21 13A9 9 0 0 1 11 3a9 9 0 1 0 10 10ZM18 3v4m-2-2h4');
  const update = palette => {
    document.documentElement.dataset.theme = palette.id;
    document.documentElement.dataset.tone = palette.tone;
  };

  let current = palettes[0];
  try { current = paletteFor(localStorage.getItem(key)); }
  catch { /* Le stockage peut être désactivé sur ce PC. */ }
  update(current);

  function button() {
    return `<button class="theme-button secondary" type="button" data-action="theme" aria-haspopup="dialog">
      <span class="theme-chips" aria-hidden="true"><i></i><i></i><i></i></span>
      Thème <span class="theme-name">${current.name}</span>${glyph('M9 5l7 7-7 7')}
    </button>`;
  }

  function option(palette) {
    return `<label class="theme-option">
      <input type="radio" name="palette" value="${palette.id}" ${palette === current ? 'checked autofocus' : ''}>
      <span class="theme-preview" data-theme="${palette.id}" data-tone="${palette.tone}" aria-hidden="true">
        <span class="mini-sidebar"></span><span class="mini-chat"></span>
      </span>
      <span class="palette-name">${palette.name}</span>
      <i aria-hidden="true">${glyph('M5 12l5 5L19 7')}</i>
    </label>`;
  }

  function section(tone, label) {
    return `<fieldset class="theme-family">
      <legend>${tone === 'light' ? light : dark}${label}</legend>
      <div class="theme-options">${palettes.filter(p => p.tone === tone).map(option).join('')}</div>
    </fieldset>`;
  }

  function open() {
    const dialog = document.getElementById('theme-picker');
    dialog.innerHTML = `<div class="dialog-heading">
        <h2 id="theme-title">Choisir un thème</h2>
        <button type="button" class="tool" aria-label="Fermer" title="Fermer" data-dismiss>${glyph('M6 6l12 12M6 18 18 6')}</button>
      </div>
      <div class="theme-scroll">
        ${section('light','Thèmes clairs')}
        ${section('dark','Thèmes sombres')}
      </div>
      <div class="actions">
        <small aria-live="polite" id="theme-caption"></small>
        <button type="button" class="secondary" data-dismiss>Annuler</button>
        <button type="button" class="primary" data-apply>Appliquer</button>
      </div>`;
    let preview = current, saved = true;
    const caption = dialog.querySelector('#theme-caption');
    caption.textContent = 'Thème actuel · ' + current.name;
    dialog.onchange = event => {
      preview = paletteFor(event.target.value);
      update(preview);
      caption.textContent = (preview === current ? 'Thème actuel · ' : 'Aperçu · ') + preview.name;
    };
    dialog.onclick = event => {
      if (event.target.closest('[data-apply]')) {
        current = preview;
        try { localStorage.setItem(key, current.id); }
        catch { saved = false; }
        dialog.close();
      } else if (event.target.closest('[data-dismiss]')) dialog.close();
      else if (event.target === dialog) {
        const {left, top, right, bottom} = dialog.getBoundingClientRect();
        if (event.clientX < left || event.clientX > right || event.clientY < top || event.clientY > bottom) dialog.close();
      }
    };
    dialog.onclose = () => {
      // Annulation, Échap et clic sur le fond restaurent aussi la palette.
      update(current);
      const summary = document.querySelector('.theme-button .theme-name');
      if (summary) summary.textContent = current.name;
      if (!saved) toast('Thème appliqué pour cette session. Le stockage de ce profil est indisponible.',true);
    };
    dialog.showModal();
  }
  return {button, open};
})();
