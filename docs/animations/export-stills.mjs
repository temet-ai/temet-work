import { copyFileSync, mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
const base = new URL('./', import.meta.url);
mkdirSync(new URL('../images/', base), { recursive: true });
for (const [name, frame] of [
  ['how-it-runs', 'frame-00-at-26.5s.png'],
  ['settings', 'frame-01-at-27.5s.png'],
  ['decisions', 'frame-02-at-28.5s.png'],
]) {
  const target = new URL(`../images/${name}.png`, base);
  copyFileSync(new URL(`.hyperframes/export-stills/${frame}`, base), target);
  console.log(fileURLToPath(target));
}
