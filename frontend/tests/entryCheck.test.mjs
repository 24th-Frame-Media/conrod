import test from 'node:test';
import assert from 'node:assert/strict';
import {
  carCount, entryConfidence, entryNote, modelWithoutMake, numberCars, numberKey, numberWho, readAlternative, sharedNumberNote, vehicleName,
} from '../src/lib/entryCheck.mjs';
import { readOf } from '../src/lib/identified.mjs';

test('the make is said once, even when the model string repeats it', () => {
  assert.equal(vehicleName('Chevrolet', 'Chevrolet Chevelle'), 'Chevrolet Chevelle');
  assert.equal(vehicleName('chevrolet', 'Chevrolet Chevelle'), 'chevrolet Chevelle');
  assert.equal(vehicleName('Ford', 'Falcon'), 'Ford Falcon');
  assert.equal(vehicleName('Ford', 'Fordson Major'), 'Ford Fordson Major');
  assert.equal(vehicleName('Mini', 'Mini'), 'Mini');
  assert.equal(vehicleName(null, 'Chevelle'), 'Chevelle');
  assert.equal(vehicleName('Ford', null), 'Ford');
  assert.equal(vehicleName('', ''), '');
  assert.equal(modelWithoutMake('Holden', 'Holden-Commodore'), 'Commodore');
});

test('the identifications list does not repeat the make either', () => {
  const row = { number: '7', attributes: JSON.stringify({ make: 'Chevrolet', model: 'Chevrolet Chevelle' }) };
  assert.equal(readOf(row).vehicle, 'Chevrolet Chevelle');
});

test('a listed car says entry list; a conflict keeps the model read in the tooltip', () => {
  const plain = entryNote({ entry: 'confirmed' });
  assert.equal(plain.kind, 'confirmed');
  assert.equal(plain.label, 'Entry list');
  assert.equal(plain.title, 'Confirmed by the entry list.');

  const conflict = { entry: 'confirmed', entry_conflict: ['make', 'model'], make: 'Ford', model: 'Mustang S650', read_make: 'Holden', read_model: 'Commodore' };
  const note = entryNote(conflict);
  assert.equal(note.kind, 'conflict');
  assert.equal(note.title, 'Car from the entry list. The model read it as Holden Commodore.');
  assert.equal(readAlternative(conflict, 'make'), 'Holden');
  // A field that agreed is not offered as an alternative.
  assert.equal(readAlternative({ ...conflict, entry_conflict: ['model'] }, 'make'), null);
});

test('a number not in the list is plainly unsure, never a percentage', () => {
  const note = entryNote({ entry: 'not_listed' });
  assert.equal(note.kind, 'not_listed');
  assert.equal(note.label, 'Not in the entry list');
  assert.equal(entryConfidence({ entry: 'not_listed' }), 'not sure');
  assert.equal(entryConfidence({ entry: 'confirmed' }), 'entry list');
  assert.equal(entryConfidence({}), null);
  assert.equal(entryNote({}), null);
  const row = { number: '21', number_conf: 0.98, attributes: JSON.stringify({ entry: 'not_listed', vlm_conf: 0.98 }) };
  assert.equal(readOf(row).confidence, 0.5);
});

test('one number on several cars: the entry car first, the others named as not in the list', () => {
  const rows = [
    { race_number: '1', entry: 'confirmed', make: 'Toyota', model: 'GR Supra' },
    { race_number: '1', entry: 'confirmed', make: 'Toyota', model: 'GR Supra', entry_conflict: ['make', 'model'], read_make: 'Ford', read_model: 'Mustang' },
    { race_number: '1', entry: 'confirmed', make: 'Toyota', model: 'GR Supra', entry_conflict: ['make', 'model'], read_make: 'Porsche', read_model: '911 GT3 R' },
    { race_number: '1', entry: 'confirmed', make: 'Toyota', model: 'GR Supra', entry_conflict: ['make', 'model'], read_make: 'Subaru', read_model: 'Crosstrek' },
    { race_number: '1', entry: 'confirmed', make: 'Toyota', model: 'GR Supra', entry_conflict: ['model'], read_make: 'Toyota', read_model: 'Corolla' },
    { race_number: '021', entry: 'not_listed', make: 'Ford', model: 'Falcon' },
    { race_number: '021', entry: 'not_listed', make: 'Holden', model: 'Commodore' },
    { race_number: '8', entry: 'confirmed', make: 'Toyota', model: 'GR Supra' },
  ];
  const cars = numberCars(rows);
  const one = cars.get('1');
  assert.equal(one.listed, 'Toyota GR Supra');
  assert.deepEqual(one.others, ['Ford Mustang', 'Porsche 911 GT3 R', 'Subaru Crosstrek']);
  assert.equal(one.unsure, false);
  assert.equal(carCount(one), 4);
  assert.equal(numberWho(one), 'Toyota GR Supra, +3 not in the entry list');
  assert.equal(
    sharedNumberNote('1', one),
    '#1 was read on 4 different cars in this album. The entry list has it as Toyota GR Supra; Ford Mustang, Porsche 911 GT3 R, Subaru Crosstrek are not in the entry list.',
  );

  const unknown = cars.get('21');
  assert.equal(unknown.listed, null);
  assert.equal(unknown.unsure, true);
  assert.equal(numberWho(unknown), 'Ford Falcon +1');
  assert.equal(sharedNumberNote('21', unknown), '#21 was read on 2 different cars in this album, and none is in the entry list.');

  const eight = cars.get('8');
  assert.equal(numberWho(eight), 'Toyota GR Supra');
  assert.equal(sharedNumberNote('8', eight), null);
});

test('with no entry list nothing is marked unsure', () => {
  const cars = numberCars([{ race_number: '5', make: 'Ford', model: 'Falcon' }, { race_number: '5', make: 'Ford', model: 'Falcon XR8' }]);
  const five = cars.get('5');
  assert.equal(five.unsure, false);
  assert.equal(numberWho(five), 'Ford Falcon');
  assert.equal(sharedNumberNote('5', five), null);
});


test('a leading zero is the same race number', () => {
  assert.equal(numberKey('02'), '2');
  assert.equal(numberKey('2'), '2');
  assert.equal(numberKey('007'), '7');
  assert.equal(numberKey('1A'), '1A');
  assert.equal(numberKey(''), null);
  const cars = numberCars([
    { race_number: '2', entry: 'confirmed', make: 'Toyota', model: 'GR Supra' },
    { race_number: '02', entry: 'confirmed', make: 'Toyota', model: 'GR Supra' },
  ]);
  assert.equal(cars.size, 1);
  assert.equal(cars.get('2').listed, 'Toyota GR Supra');
  assert.deepEqual(cars.get('2').others, []);
});
