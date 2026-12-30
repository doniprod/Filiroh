// À lancer depuis le projet. Un chemin vers une autre version du dossier ui
// permet de mesurer les deux versions sur la même instance de Chromium.
// Ajouter --android pour la disposition téléphone avec le même pont simulé.
const { chromium } = require('playwright');
const path = require('node:path');
const assert = require('node:assert/strict');
const fs = require('node:fs');

// Hors chronométrage. La fenêtre contient déjà 2 000 messages, dont un fichier.
async function checkUpdates(mobile) {
  const original = window.ipc, requests = [], replies = [];
  window.ipc = { postMessage(raw) {
    const request = JSON.parse(raw);
    if (request.cmd !== 'state') throw Error('Commande inattendue');
    requests.push(request);
    window.reply(request.seq, replies.shift(), null);
  }};
  try {
    replies.push({ ...state, revision: '1' });
    await refresh();
    const log = document.getElementById('log');
    const previous = log.querySelectorAll('article');
    const added = { ...state.messages.at(-1), id: 'f'.repeat(32), mine: false, text: 'Nouveau' };
    const delta = { ...state, messages: [added], reuse: { from: 1, count: 1999 }, revision: '2' };
    replies.push(delta);
    await refresh(true);
    if (!requests.at(-1).historyDelta || requests.at(-1).since !== '1' ||
        state.messages.length !== 2000 || log.querySelector('article') !== previous[1] ||
        log.lastElementChild.dataset.id !== added.id)
      throw Error('Décalage incorrect de la discussion');

    // Les indices de progression suivent le tableau reconstruit.
    const index = state.messages.findIndex(m => m.file);
    replies.push({ revision: '3', transfers: [{ index, progress: 980000 }] });
    await refresh(true);
    if (document.querySelector('progress').value !== 98) throw Error('Progression décalée');
    replies.push({ ...delta, reuse: { from: 2, count: 1999 } },
      { ...state, reuse: undefined, revision: '4' });
    await refresh(true);
    if (requests.at(-2).since !== '3' || requests.at(-1).since !== '' || state.revision !== '4')
      throw Error('État complet manquant après un index incorrect');

    const before = requests.length;
    Object.defineProperty(document, 'hidden', { value: true, configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));
    if (!mobile) replies.push({ unchanged: true });
    await refresh(true);
    if (mobile ? pollDelay !== 0 || requests.length !== before :
        requests.length !== before + 1 || !requests.at(-1).unreadOnly || requests.at(-1).room || requests.at(-1).peer)
      throw Error('Relecture inutile de la discussion masquée');
    if (state.revision !== '4') throw Error('Discussion remplacée en arrière-plan');

    replies.push({ unchanged: true, revision: '4' });
    delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
    await new Promise(resolve => setTimeout(resolve, 0));
    if (pollDelay !== 300 || requests.at(-1).since !== '4' || replies.length)
      throw Error('Absence de contrôle immédiat au retour');
  } finally {
    delete document.hidden;
    window.ipc = original;
  }
}

(async () => {
  const browser = await chromium.launch();
  try {
    console.log('Chromium', browser.version());
    const builds = {};
    const android = process.argv.includes('--android');
    const previous = process.argv.slice(2).find(arg => arg !== '--android');
    if (previous) builds.before = path.resolve(previous);
    builds.after = path.resolve('ui');
    const runs = 15;
    const data = {};
    for (const [version, base] of Object.entries(builds)) {
      const page = await browser.newPage({
        viewport: android ? { width: 390, height: 844 } : { width: 1170, height: 790 },
        isMobile: android, hasTouch: android,
      });
      const errors = [];
      page.on('pageerror', (err) => {
        errors.push(err);
        console.error(err);
      });
      await page.route('https://filiroh.localhost/**', (route) => {
        const name = new URL(route.request().url()).pathname.slice(1) || 'index.html';
        return route.fulfill({
          path: path.join(base, name),
          headers: {
            'Content-Security-Policy':
              "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
          },
        });
      });
      await page.addInitScript(mobile => {
        if (mobile) window.FilirohAndroid = {};
        window.setInterval = () => 0;
        const me = {
          id: 'f'.repeat(64),
          name: 'Alex',
          internet: false,
          relay: false,
          mdns: true,
          lan: '',
          downloads: 'C:\\A',
        };
        const sender = {
          id: 'b'.repeat(64),
          name: 'Camille Dupont',
          route: 'direct',
          kind: 'friend',
          preview: 'Bonjour, merci !',
          ts: 1780100000000,
          unread: 0,
        };
        const people = [
          sender,
          { ...me, route: 'self' },
          { id: 'a'.repeat(64), name: 'Julien', route: 'offline' },
          { id: 'd'.repeat(64), name: 'Chloé', route: 'relay' },
        ];
        const room = {
          id: 'e'.repeat(32),
          owner: sender.id,
          kind: 'joined',
          name: 'Projet Horizon',
          mesh: true,
          ts: 1780100000000,
          preview: 'Bonjour, merci !',
          unread: 0,
          members: people.map((p, i) => ({ ...p, kind: i ? 'joined' : 'owner' })),
        };
        const sample = {
          me,
          rooms: [room],
          nearby: [],
          groups: [],
          contacts: [sender],
          messages: [],
          peer: '',
          room: '',
          group: '',
          more: false,
        };
        window.ipc = {
          postMessage: (s) => {
            const q = JSON.parse(s);
            const response =
              q.cmd === 'state' ? { ...sample, peer: q.peer, room: q.room, group: q.group } : null;
            window.reply(q.seq, response, null);
          },
        };
        window.data = { sample, people, room };
      }, android);
      await page.goto('https://filiroh.localhost/');
      await page.waitForSelector('#contacts');
      for (const kind of ['private', 'room']) {
        const results = await page.evaluate(
          async ({ kind, runs }) => {
            const { sample, people, room } = window.data;
            if (kind === 'private') select(people[0].id);
            else selectRoom(room.id);
            await new Promise((resolve) => setTimeout(resolve, 30));
            limit = 2000;
            const message = (i) => {
              const author = people[i % 4],
                file = i === 1112;
              return {
                id: i.toString(16).padStart(32, '0'),
                mine: i % 4 === 1,
                ts: 1780100000000 + i * 90000,
                text: file
                  ? ''
                  : 'Le rendez-vous est prévu pour demain matin. Voilà le programme complet et les prochaines étapes. Ligne ' +
                    i +
                    '.',
                file: file
                  ? { name: 'Documents du projet.zip', size: 1000000, hash: '0'.repeat(64) }
                  : null,
                progress: file ? 200000 : 0,
                status: file ? 'transferring' : i % 4 === 1 ? 'sent' : 'received',
                error: '',
                ...(kind === 'room' ? { name: author.name, author: author.id } : {}),
              };
            };
            const current = {
              ...state,
              messages: Array.from({ length: 2000 }, (_, i) => message(i)),
              more: true,
            };
            const log = document.getElementById('log');
            function draw() {
              // Isolate rendering from the bridge and JSON parsing. Force layout inside the timer.
              state = JSON.parse(JSON.stringify(current));
              const start = performance.now();
              render();
              const height = log.scrollHeight;
              const elapsed = performance.now() - start;
              if (height < 20000) throw Error('missing timeline');
              return elapsed;
            }
            const cold = draw();
            await new Promise((resolve) => requestAnimationFrame(resolve));
            const measures = { idle: [], progress: [], append: [] },
              retained = [];
            let next = 2000;
            const first = log.querySelector('article[data-id="' + message(1010).id + '"]');
            const control = log.querySelector('article[data-id="' + message(1112).id + '"] progress');
            for (let n = -2; n < runs; ++n) {
              const idle = draw();
              const f = current.messages.find((m) => m.file);
              f.progress += 31000;
              const progress = draw();
              current.messages.shift();
              current.messages.push(message(next++));
              const append = draw();
              if (n >= 0) {
                measures.idle.push(idle);
                measures.progress.push(progress);
                measures.append.push(append);
              }
              retained.push(first === log.querySelector('article[data-id="' + message(1010).id + '"]'));
              if (log.querySelectorAll('article').length !== 2000) throw Error('count changed');
              if (log.querySelector('progress').value !== Math.floor((100 * f.progress) / f.file.size))
                throw Error('progress not updated');
              if (log.lastElementChild.dataset.id !== current.messages.at(-1).id)
                throw Error('wrong order');
            }
            const summary = Object.fromEntries(
              Object.entries(measures).map(([k, arr]) => {
                const list = [...arr].sort((a, b) => a - b);
                return [
                  k,
                  {
                    median: +list[Math.floor(list.length / 2)].toFixed(2),
                    min: +list[0].toFixed(2),
                    max: +list.at(-1).toFixed(2),
                  },
                ];
              }),
            );
            return {
              summary,
              cold,
              measures,
              retained: retained.every(Boolean),
              keptProgress: control === log.querySelector('progress'),
            };
          },
          { kind, runs },
        );
        data[version + '_' + kind] = results;
        if (version === 'after') {
          assert(results.retained && results.keptProgress);
          await page.evaluate(checkUpdates, android);
        }
        console.log(
          version,
          kind,
          JSON.stringify(results.summary),
          'cold',
          results.cold,
          'retained',
          results.retained,
          'keptProgress',
          results.keptProgress,
        );
      }
      await page.close();
      assert.deepEqual(errors, []);
    }
    fs.mkdirSync('target', { recursive: true });
    fs.writeFileSync(
      path.resolve(android ? 'target/rendu-android.json' : 'target/rendu.json'),
      JSON.stringify({ browser: browser.version(), runs, data }, null, 2),
    );
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
