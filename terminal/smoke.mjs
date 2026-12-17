// Run after cargo build --locked --release --target wasm32-unknown-unknown.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { readFile } from 'node:fs/promises'

const file = resolve(process.env.CARGO_TARGET_DIR || fileURLToPath(new URL('./target/', import.meta.url)), 'wasm32-unknown-unknown/release/specpnt_terminal.wasm')
const { instance } = await WebAssembly.instantiate(await readFile(file), {})
const wasm = instance.exports
const frame = input => {
  const bytes = new TextEncoder().encode(JSON.stringify(input))
  const ptr = wasm.reserve_input(bytes.length)
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes)
  const length = wasm.render_frame()
  const data = new Uint8Array(wasm.memory.buffer, wasm.output_ptr(), length)
  const result = JSON.parse(new TextDecoder().decode(data))
  assert(!result.error, result.error)
  return result
}
const key = (key, mods = 0) => frame({ key, mods })
const text = view => view.runs.map(run => run[2]).join(' ')
const type = s => [...s].map(ch => key(ch)).at(-1)
const init = {
  snapshot: {
    project: {name:'Reader'},
    areas: [{code:'READ',title:'Reader'}],
    requirements: [{area:'READ',id:'READ-001',statement:'Read text.',status:'accepted',priority:'must'}]
  },
  history: []
}
assert.match(text(frame({init})), /READ-001.*Read text\./)
assert.match(text(key('i')), /no Git, agent or network/)
const edit = key('e').effect
assert.equal(edit.type, 'edit')
assert.match(edit.text, /statement: Read text\./)
assert.equal(frame({update:{}}).effect, null)
assert.equal(key('e').effect.type, 'edit')
const saved = frame({update:{text:edit.text.replace('Read text.', 'Read café text.'), now:1750000000}}).effect
assert.equal(saved.type, 'save')
assert.equal(saved.snapshot.requirements[0].statement, 'Read café text.')
assert.equal(saved.history[0].before.statement, 'Read text.')
assert.equal(saved.history[0].actor, 'browser')
assert.match(text(type('6gt')), /browser/)
assert.match(text(type('1gt')), /Read café text\./)
assert.match(text(frame({init:saved,cols:80,rows:18})), /READ-001/)
assert.match(text(frame({init})), /Read text\./)
assert(key('q').quit)
console.log('Specpnt terminal smoke passed')
