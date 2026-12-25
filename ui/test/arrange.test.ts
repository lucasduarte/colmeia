import assert from 'node:assert/strict';
import { test } from 'node:test';
import { gridColumns, leader } from '../src/arrange.ts';

test('a miniatura usa as colunas que as janelas vão ter', () => {
  const counts = [1, 2, 3, 4, 6, 9, 12], wide = { w: 2560, h: 1392 }, tall = { w: 1080, h: 1872 };
  // Os mesmos números de `colunas_da_grade` em `crates/core/src/layout.rs`.
  assert.deepEqual(counts.map((n) => gridColumns(n, 0, wide)), [1, 2, 2, 3, 3, 4, 4]);
  assert.deepEqual(counts.map((n) => gridColumns(n, 0, tall)), [1, 1, 1, 1, 2, 2, 2]);
  assert.deepEqual([gridColumns(4, 4, wide), gridColumns(3, 6, wide), gridColumns(5, 1, wide)], [4, 3, 1]);
});

// A coroa voltava para a primeira da lista, em vez de ficar com quem comandava ou com a escolhida.
test('a principal é quem comanda, depois a escolhida, depois a primeira à vista', () => {
  const ids = ['a', 'b', 'c'], onScreen = ['b', 'c'];
  assert.equal(leader({ syncing: 'c', chosen: 'b', ids, onScreen }), 'c');
  assert.equal(leader({ chosen: 'c', ids, onScreen }), 'c');
  assert.equal(leader({ chosen: 'fechou', ids, onScreen }), 'b');
  assert.equal(leader({ chosen: '', ids, onScreen: [] }), 'a', 'com todas escondidas, a primeira da lista');
  assert.equal(leader({ chosen: 'c', ids: [], onScreen: [] }), undefined);
});
