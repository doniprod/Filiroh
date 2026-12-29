// À lancer depuis le projet. Un chemin vers une autre version du dossier ui
// permet de mesurer les deux versions sur la même instance de Chromium.
const { chromium } = require('playwright');
const path = require('node:path');
const assert = require('node:assert/strict');
const fs = require('node:fs');
(async () => {
  const browser = await chromium.launch();
  try {
    console.log('Chromium', browser.version());
    const builds = {};
    if (process.argv[2]) builds.before = path.resolve(process.argv[2]);
    builds.after = path.resolve('ui');
    const runs = 15;
    const data = {};
    for (const [version, base] of Object.entries(builds)) {
      const page = await browser.newPage({ viewport: { width: 1170, height: 790 } });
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
      await page.addInitScript(() => {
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
      });
      await page.goto('https://filiroh.localhost/');
      await page.waitForSelector('.home');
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
      path.resolve('target/rendu.json'),
      JSON.stringify({ browser: browser.version(), runs, data }, null, 2),
    );
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
