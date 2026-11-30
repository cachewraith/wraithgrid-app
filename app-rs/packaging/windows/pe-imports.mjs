// Prints the DLLs a Windows program loads (import and delay-import tables), one per line:
// `node pe-imports.mjs <exe>`. Not a text search: the app embeds its release notes, which may
// name a DLL.
import fs from 'node:fs'
import process from 'node:process'

const b = fs.readFileSync(process.argv[2])
const pe = b.readUInt32LE(0x3c)
if (b.toString('latin1', pe, pe + 4) !== 'PE\0\0') throw new Error('not a PE file')
const optional = pe + 24
if (b.readUInt16LE(optional) !== 0x20b) throw new Error('not a 64-bit PE file')
const sections = Array.from({ length: b.readUInt16LE(pe + 6) }, (_, i) => {
  const s = optional + b.readUInt16LE(pe + 20) + i * 40
  return {
    va: b.readUInt32LE(s + 12),
    size: Math.max(b.readUInt32LE(s + 8), b.readUInt32LE(s + 16)),
    raw: b.readUInt32LE(s + 20)
  }
})
const offset = (rva) => {
  const s = sections.find((x) => rva >= x.va && rva < x.va + x.size)
  if (!s) throw new Error(`no section for RVA ${rva}`)
  return rva - s.va + s.raw
}
const text = (rva) => {
  const o = offset(rva)
  return b.toString('latin1', o, b.indexOf(0, o))
}
// Data directory entry, descriptor size, where the DLL's name is in it.
const names = (entry, size, nameAt) => {
  const rva = b.readUInt32LE(optional + 112 + entry * 8)
  if (!rva) return []
  const out = []
  for (let o = offset(rva); b.readUInt32LE(o + nameAt); o += size)
    out.push(text(b.readUInt32LE(o + nameAt)))
  return out
}
const dlls = [...names(1, 20, 12), ...names(13, 32, 4)]
if (!dlls.length) throw new Error('no imports found')
process.stdout.write(dlls.join('\n') + '\n')
