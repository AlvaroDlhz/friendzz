// Leer, comparar y escribir capturas de Chrome (PNG de 8 bits sin entrelazar).
import { crc32, deflateSync, inflateSync } from 'node:zlib';

export function read(file) {
  const width = file.readUInt32BE(16);
  const height = file.readUInt32BE(20);
  const [bits, color, , , interlace] = file.subarray(24, 29);
  const bpp = { 2: 3, 6: 4 }[color];
  if (bits !== 8 || !bpp || interlace) throw new Error('formato de PNG no previsto');
  const parts = [];
  for (let at = 8; at < file.length;) {
    const size = file.readUInt32BE(at);
    if (file.toString('latin1', at + 4, at + 8) === 'IDAT') parts.push(file.subarray(at + 8, at + 8 + size));
    at += size + 12;
  }
  const raw = inflateSync(Buffer.concat(parts));
  const row = width * bpp;
  const data = Buffer.alloc(row * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (row + 1)];
    for (let x = 0; x < row; x++) {
      const i = y * row + x;
      const left = x >= bpp ? data[i - bpp] : 0;
      const up = y ? data[i - row] : 0;
      const corner = y && x >= bpp ? data[i - row - bpp] : 0;
      let guess = 0;
      if (filter === 1) guess = left;
      if (filter === 2) guess = up;
      if (filter === 3) guess = (left + up) >> 1;
      if (filter === 4) {
        const p = left + up - corner;
        const [a, b, c] = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - corner)];
        guess = a <= b && a <= c ? left : b <= c ? up : corner;
      }
      data[i] = raw[y * (row + 1) + 1 + x] + guess;
    }
  }
  return { width, height, bpp, data };
}

/**
 * Menos puntos que estos, y así de parecidos, son cosa de Chrome: en la portada
 * de main dos puntos sueltos cambian solos 14 niveles de una pasada a otra.
 */
const FEW = 5;
const FAINT = 16;

/**
 * Compara la versión nueva con la de main. `again` es main otra vez: lo que ya
 * cambia entre dos pasadas de main (un cursor, una hora) no cuenta, y se dice.
 */
export function compare(main, next, again) {
  const { width, height, bpp } = main;
  if ([next, again].some((p) => p.width !== width || p.height !== height || p.bpp !== bpp))
    return { changed: width * height, noise: 0, box: 'otro tamaño' };
  const picture = Buffer.alloc(width * height * 3);
  let changed = 0;
  let strongest = 0;
  let noise = 0;
  let [x0, y0, x1, y1] = [width, height, -1, -1];
  for (let p = 0; p < width * height; p++) {
    let there = false;
    let worst = 0;
    let unstable = false;
    for (let c = 0; c < 3; c++) {
      const v = main.data[p * bpp + c];
      const gap = Math.abs(v - next.data[p * bpp + c]);
      if (gap > 2) there = true;
      worst = Math.max(worst, gap);
      if (Math.abs(v - again.data[p * bpp + c]) > 2) unstable = true;
      picture[p * 3 + c] = next.data[p * bpp + c] / 3;
    }
    if (unstable) noise++;
    else if (there) {
      changed++;
      strongest = Math.max(strongest, worst);
      const [x, y] = [p % width, Math.floor(p / width)];
      [x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x), Math.max(y1, y)];
      picture[p * 3] = 255;
    }
  }
  if (changed < FEW && strongest <= FAINT) return { changed: 0, noise: noise + changed, box: '' };
  return {
    changed,
    noise,
    box: changed ? `${x0},${y0} a ${x1},${y1}` : '',
    picture: write(width, height, picture),
  };
}

function write(width, height, rgb) {
  const chunk = (type, data) => {
    const out = Buffer.alloc(data.length + 12);
    out.writeUInt32BE(data.length);
    out.write(type, 4, 'latin1');
    data.copy(out, 8);
    out.writeUInt32BE(crc32(out.subarray(4, data.length + 8)), data.length + 8);
    return out;
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width);
  head.writeUInt32BE(height, 4);
  head.set([8, 2, 0, 0, 0], 8);
  const raw = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y++) rgb.copy(raw, y * (width * 3 + 1) + 1, y * width * 3, (y + 1) * width * 3);
  const sign = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  return Buffer.concat([
    sign,
    chunk('IHDR', head),
    chunk('IDAT', deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}
