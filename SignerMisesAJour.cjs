'use strict';
// Signature détachée des deux paquets finaux avant dépôt sur GitHub.
// La clé privée chiffrée et sa phrase secrète restent hors du dépôt.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const [folder, tag, pem] = process.argv.slice(2);
const match = /^v?((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))$/.exec(tag);
if (!folder || !match || !pem || !process.env.FILI_UPDATE_SECRET) {
  throw new Error('Définir FILI_UPDATE_SECRET puis lancer node SignerMisesAJour.cjs <dossier> <vX.Y.Z> <clé.pem>');
}
const key = crypto.createPrivateKey({
  key:fs.readFileSync(pem), passphrase:process.env.FILI_UPDATE_SECRET,
});
const publicKey = crypto.createPublicKey(key);
const publicBytes = Buffer.from(publicKey.export({format:'jwk'}).x, 'base64url');
const code = fs.readFileSync(path.join(__dirname, 'src/updates.rs'), 'utf8');
if (key.asymmetricKeyType !== 'ed25519' || !code.includes('const KEY: &str = "' + publicBytes.toString('base64') + '"')) {
  throw new Error('Cette clé ne correspond pas à la clé publique intégrée dans Filiroh.');
}
const signatures = {};
for (const name of ['Filiroh-Windows-x64.zip', 'Filiroh-Android-' + match[1] + '.apk']) {
  const file = fs.readFileSync(path.join(folder, name));
  if (!file.length || file.length > 256 * 1024 * 1024) throw new Error('Taille incorrecte de ' + name);
  const hash = crypto.createHash('sha256').update(file).digest('hex');
  const message = Buffer.from(['Filiroh-v1', tag, name, file.length, hash, ''].join('\n'));
  const signature = crypto.sign(null, message, key);
  if (!crypto.verify(null, message, publicKey, signature)) throw new Error('Signature incorrecte de ' + name);
  signatures[name] = signature.toString('base64');
  console.log(hash, name);
}
fs.writeFileSync(path.join(folder, 'Filiroh-Signatures.json'), JSON.stringify(signatures, null, 2) + '\n');
