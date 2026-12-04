import test from 'node:test';
import assert from 'node:assert/strict';
import { carDetail, carTitle, positionLine, shotLines, starSource } from '../src/lib/inspector.mjs';

test('the head names the car by number and make, then falls back to what was read', () => {
  assert.equal(carTitle({ number: '17', vehicle: 'Ford Mustang GT' }, 'IMG_1.CR3'), '#17 Ford Mustang GT');
  assert.equal(carTitle({ vehicle: 'Ford Mustang GT' }, 'IMG_1.CR3'), 'Ford Mustang GT');
  assert.equal(carTitle({ number: '17' }, 'IMG_1.CR3'), '#17');
  assert.equal(carTitle({ plate: 'TSM17' }, 'IMG_1.CR3'), 'TSM17');
  assert.equal(carTitle({}, 'IMG_1.CR3'), 'IMG_1.CR3');
});

test('the detail line joins team, colour and plate, and shows the plate only beside a name', () => {
  assert.equal(carDetail({ team: 'Trackside Motorsport', colour: 'red', plate: 'TSM17', vehicle: 'Ford Mustang GT' }), 'Trackside Motorsport · red · TSM17');
  assert.equal(carDetail({ team: 'Trackside', plate: 'TSM17' }), 'Trackside');
  assert.equal(carDetail({}), '');
});

test('the position line says where the frame is in its burst and where the burst is in the album', () => {
  assert.equal(positionLine({ index: 0, size: 5, burst: 1, bursts: 13 }), 'Burst 1 of 13, frame 1 of 5');
  assert.equal(positionLine({ index: 0, size: 1, burst: 2, bursts: 13 }), 'Burst 2 of 13');
  assert.equal(positionLine({ index: -1, size: 0, burst: 0, bursts: 0 }), '');
});

test('shot lines split the camera, its settings and the date', () => {
  const lines = shotLines({ camera: 'Canon EOS R7', lens: 'EF100-400mm', focal_length: 400, exposure_time: 0.001, f_number: 5.6, iso: 400 });
  assert.equal(lines.camera, 'Canon EOS R7 · EF100-400mm');
  assert.equal(lines.settings, '400 mm · 1/1000 s · ƒ/5.6 · ISO 400');
  assert.equal(lines.taken, '');
  assert.deepEqual(shotLines(null), { camera: '', settings: '', taken: '' });
});

test('stars say whether they were measured or set by hand', () => {
  assert.equal(starSource({ manual_stars: null }), 'Measured');
  assert.equal(starSource({ manual_stars: 3 }), 'By hand');
  assert.equal(starSource(null), 'Measured');
});
