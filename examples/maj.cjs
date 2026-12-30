// Depuis la racine, avec Playwright et Chromium installés : node examples/maj.cjs
// Le pont natif est simulé. Aucune requête ne part vers GitHub.
const { chromium } = require('playwright');
const path = require('node:path');
const assert = require('node:assert/strict');

async function test(browser, android) {
  const page = await browser.newPage({
    viewport: android ? { width: 320, height: 680 } : { width: 1040, height: 720 },
    isMobile: android, hasTouch: android,
  });
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.route('https://filiroh.localhost/**', route => {
    const file = new URL(route.request().url()).pathname.slice(1) || 'index.html';
    return route.fulfill({ path: path.resolve('ui', file) });
  });
  await page.addInitScript(mobile => {
    if (mobile) window.FilirohAndroid = {};
    localStorage.setItem('filiroh.theme', mobile ? 'minuit' : 'lagon');
    const me = {
      id:'a'.repeat(64), version:'1.0.0', name:location.search === '?new' ? '' : 'Alex',
      internet:!location.search, mdns:true, downloads:'Documents',
    };
    window.checks = [];
    window.opened = [];
    window.actions = [];
    window.progressBytes = 2048;
    window.ipc = { postMessage(raw) {
      const request = JSON.parse(raw);
      const {seq, cmd} = request;
      if (cmd === 'state') {
        return reply(seq, {me, contacts:[], rooms:[], groups:[], nearby:[], messages:[]}, null);
      }
      if (cmd === 'profile') Object.assign(me, {name:request.name, internet:request.internet});
      if (cmd === 'check_updates') {
        checks.push(request.manual);
        window.localOptIn = request.localOptIn;
        window.finish = (data, error = null) => reply(seq, data, error);
        return;
      }
      if (cmd === 'update_progress') {
        return reply(seq, {downloaded:progressBytes,total:4096}, null);
      }
      if (['download_update','cancel_update','install_update'].includes(cmd)) {
        actions.push([cmd, request.tag]);
        if (cmd === 'download_update') {
          window.downloadFinished = (error = null) => reply(seq, null, error);
          return;
        }
        if (cmd === 'cancel_update') window.downloadFinished('Annulation.');
        if (cmd === 'install_update') return reply(seq, null, window.installError || null);
      }
      if (cmd === 'open_release') opened.push(request.tag);
      reply(seq, null, null);
    }};
  }, android);
  const openAbout = async () => {
    await page.click('#self');
    await page.click('[data-action="about"]');
  };
  const status = page.locator('#update-status');
  const manual = page.locator('[data-action="check-updates"]');
  const automatic = page.locator('#startup-check');
  const notice = page.locator('#update-notice');
  const available = {status:'available', version:'1.0.1', tag:'v1.0.1', size:4096, ready:false};
  const download = '[data-action="download-update"]';
  const install = '[data-action="install-update"]';
  const confirm = page.locator('[data-action="confirm-install"]');
  const close = '#modal [data-action="close"]';

  await page.goto('https://filiroh.localhost/');
  await page.focus('#search');
  await page.evaluate(() => refresh());
  assert.deepEqual(await page.evaluate(() => checks), [false]);
  await page.evaluate(data => finish(data), available);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'search');
  assert.match(await notice.innerText(), /1\.0\.1/);
  assert.match(await notice.locator(download).innerText(), /Télécharger.*4.*Ko/);
  await notice.locator(download).click();
  await page.waitForSelector('#update-notice progress[value="2048"]');
  assert.match(await notice.innerText(), /2.*Ko \/ 4.*Ko/);
  await openAbout();
  assert.ok(await manual.isDisabled());
  assert.equal(await page.locator('#about progress').getAttribute('value'), '2048');
  await page.click('#about [data-action="cancel-update"]');
  assert.match(await status.innerText(), /annulé/);
  assert.ok(await manual.isEnabled());
  await page.click(close);
  await notice.locator('[data-action="dismiss-release"]').click();
  await page.evaluate(() => refresh());
  assert.equal(await notice.innerText(), '');
  await openAbout();
  assert.ok(await automatic.isChecked());
  assert.match(await status.innerText(), /1\.0\.1/);
  assert.ok(await page.evaluate(() => {
    const modal = document.getElementById('modal');
    return modal.scrollWidth <= modal.clientWidth;
  }));
  await page.click('#about ' + download);
  await page.evaluate(() => downloadFinished('Échec réseau. Réessayez.'));
  assert.match(await page.locator('#about .update-error').innerText(), /Échec réseau/);
  await page.click('#about ' + download);
  await page.evaluate(() => { window.progressBytes = 4096; });
  await page.waitForSelector('#about progress[value="4096"]');
  assert.match(await page.locator('#about .update-meter').innerText(), /Vérification/);
  await page.evaluate(() => downloadFinished());
  assert.ok(await page.locator('#about ' + install).isVisible());
  assert.deepEqual(await page.evaluate(() => actions), [
    ['download_update','v1.0.1'], ['cancel_update','v1.0.1'],
    ['download_update','v1.0.1'], ['download_update','v1.0.1']
  ]);
  await page.fill('#name','Béatrice');
  await page.click('#about ' + install);
  assert.equal(await page.inputValue('#name'), 'Béatrice');
  assert.match(await page.locator('#errors').innerText(), /Enregistrez/);
  await page.fill('#name','Alex');
  await page.evaluate(() => drafts.set('abc','Message non envoyé'));
  await page.click('#about ' + install);
  assert.ok(await confirm.isDisabled());
  await page.click('#modal .actions [data-action=close]');
  assert.equal(await page.evaluate(() => drafts.get('abc')), 'Message non envoyé');
  await notice.locator(install).click();
  assert.match(await page.locator('#modal').innerText(), android ? /autorisez les installations/ : /redémarrer/);
  await page.check('#discard-drafts');
  assert.ok(await confirm.isEnabled());
  await page.evaluate(() => { window.installError = 'Mise à jour à retélécharger. Fichier absent.'; });
  await confirm.click();
  assert.ok(await notice.locator(download).isVisible());
  assert.match(await notice.innerText(), /Fichier absent/);
  assert.equal(await page.evaluate(() => drafts.get('abc')), 'Message non envoyé');
  await page.evaluate(() => { drafts.clear(); window.installError = 'Transfert en cours.'; });
  await openAbout();
  await manual.click();
  await page.evaluate(data => finish({...data, ready:true}), available);
  await page.click('#about ' + install);
  assert.ok(await confirm.isEnabled());
  await confirm.click();
  assert.match(await page.locator('#errors').innerText(), /Transfert en cours/);
  await page.evaluate(() => { window.installError = null; });
  await confirm.click();
  assert.ok(!(await page.locator('#modal').isVisible()));
  assert.deepEqual(await page.evaluate(() => actions.slice(-3)), Array(3).fill(['install_update','v1.0.1']));
  assert.deepEqual(await page.evaluate(() => opened), []);
  await openAbout();
  await page.click('#about [data-action="open-release"]');
  assert.deepEqual(await page.evaluate(() => opened), ['v1.0.1']);
  await manual.click();
  assert.ok(await manual.isDisabled());
  await page.evaluate(() => finish({status:'current', version:'1.0.0', tag:'v1.0.0'}));
  assert.match(await status.innerText(), /à jour/);
  assert.deepEqual(await page.evaluate(() => checks), [false, true, true]);

  await page.goto('https://filiroh.localhost/?local');
  await openAbout();
  assert.ok(!(await automatic.isChecked()));
  assert.deepEqual(await page.evaluate(() => checks), []);
  await manual.click();
  await page.evaluate(() => finish({status:'empty', version:null, tag:null}));
  assert.match(await status.innerText(), /Aucune version stable/);
  assert.deepEqual(await page.evaluate(() => checks), [true]);
  assert.equal(await page.evaluate(() => localOptIn), false);
  await automatic.check();
  await page.reload();
  await openAbout();
  assert.ok(await automatic.isChecked());
  assert.deepEqual(await page.evaluate(() => checks), [false]);
  assert.equal(await page.evaluate(() => localOptIn), true);
  await page.evaluate(() => finish({status:'empty'}));
  await automatic.uncheck();
  await page.reload();
  await openAbout();
  assert.deepEqual(await page.evaluate(() => checks), []);

  await page.goto('https://filiroh.localhost/?new');
  assert.deepEqual(await page.evaluate(() => checks), []);
  await page.fill('#name', 'Alex');
  await page.check('[name=internet][value=true]');
  await page.click('#profile button[type=submit]');
  await page.waitForSelector('#self');
  await page.evaluate(() => finish(null, 'GitHub indisponible.'));
  await page.evaluate(() => refresh());
  assert.deepEqual(await page.evaluate(() => checks), [false]);
  assert.equal(await page.locator('.toast').count(), 0);
  await openAbout();
  assert.match(await status.innerText(), /indisponible/);
  assert.ok(await manual.isEnabled());
  await automatic.uncheck();
  await page.goto('https://filiroh.localhost/');
  await openAbout();
  assert.deepEqual(await page.evaluate(() => checks), []);
  await automatic.check();
  assert.deepEqual(await page.evaluate(() => checks), [false]);
  assert.equal(await page.evaluate(() => localOptIn), false);
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  const browser = await chromium.launch();
  try {
    for (const android of [false, true]) {
      await test(browser, android);
      console.log(android ? 'Android OK' : 'Windows OK');
    }
  } finally { await browser.close(); }
})().catch(err => {
  console.error(err);
  process.exitCode = 1;
});
