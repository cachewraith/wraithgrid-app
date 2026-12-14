//! Prints the DLLs a 64-bit Windows program loads (import and delay-import tables), one per
//! line: `pe-imports <exe>`. Not a text search: the app embeds its release notes, which may name
//! a DLL. app-rs/packaging/windows/package.sh runs it to check that neither the app nor the host
//! needs the Visual C++ runtime. Exits 1 with the reason on stderr when the file isn't a 64-bit
//! PE file or imports nothing.

use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: pe-imports <exe>");
        return ExitCode::FAILURE;
    };
    let result = std::fs::read(&path)
        .map_err(|e| format!("{}: {e}", path.to_string_lossy()))
        .and_then(|b| dlls(&b));
    match result {
        Ok(dlls) => {
            for d in dlls {
                println!("{d}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("pe-imports: {e}");
            ExitCode::FAILURE
        }
    }
}

struct Section {
    va: u32,
    size: u32,
    raw: u32,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| format!("truncated at {at}"))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("truncated at {at}"))
}

/// The DLL names from the import table, then the delay-import table.
fn dlls(b: &[u8]) -> Result<Vec<String>, String> {
    let pe = u32_at(b, 0x3c)? as usize;
    if b.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err("not a PE file".into());
    }
    let optional = pe + 24;
    if u16_at(b, optional)? != 0x20b {
        return Err("not a 64-bit PE file".into());
    }
    let table = optional + u16_at(b, pe + 20)? as usize;
    let sections = (0..u16_at(b, pe + 6)? as usize)
        .map(|i| {
            let s = table + i * 40;
            Ok(Section {
                va: u32_at(b, s + 12)?,
                size: u32_at(b, s + 8)?.max(u32_at(b, s + 16)?),
                raw: u32_at(b, s + 20)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let offset = |rva: u32| -> Result<usize, String> {
        let s = sections
            .iter()
            .find(|s| rva >= s.va && (rva as u64) < s.va as u64 + s.size as u64)
            .ok_or_else(|| format!("no section for RVA {rva}"))?;
        Ok((rva - s.va) as usize + s.raw as usize)
    };
    // Latin-1, up to the NUL.
    let text = |rva: u32| -> Result<String, String> {
        let o = offset(rva)?;
        let rest = b.get(o..).ok_or_else(|| format!("truncated at {o}"))?;
        let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
        Ok(rest[..end].iter().map(|&c| c as char).collect())
    };
    // Data directory entry, descriptor size, where the DLL's name is in it.
    let names = |entry: usize, size: usize, name_at: usize| -> Result<Vec<String>, String> {
        let rva = u32_at(b, optional + 112 + entry * 8)?;
        let mut out = Vec::new();
        if rva == 0 {
            return Ok(out);
        }
        let mut o = offset(rva)?;
        loop {
            let name = u32_at(b, o + name_at)?;
            if name == 0 {
                return Ok(out);
            }
            out.push(text(name)?);
            o += size;
        }
    };
    let mut dlls = names(1, 20, 12)?;
    dlls.extend(names(13, 32, 4)?);
    if dlls.is_empty() {
        return Err("no imports found".into());
    }
    Ok(dlls)
}

#[cfg(test)]
mod tests {
    use super::dlls;

    fn put16(b: &mut [u8], at: usize, v: u16) {
        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn put32(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A minimal PE32+ file: one section (RVA 0x1000, file offset 0x200), two imports and one
    /// delay import.
    fn crafted() -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[..2].copy_from_slice(b"MZ");
        let pe = 0x80;
        put32(&mut b, 0x3c, pe as u32);
        b[pe..pe + 4].copy_from_slice(b"PE\0\0");
        put16(&mut b, pe + 6, 1); // sections
        put16(&mut b, pe + 20, 240); // optional header size
        let optional = pe + 24;
        put16(&mut b, optional, 0x20b);
        put32(&mut b, optional + 112 + 8, 0x1000); // import table
        put32(&mut b, optional + 112 + 13 * 8, 0x1080); // delay-import table
        let s = optional + 240;
        put32(&mut b, s + 8, 0x180); // virtual size
        put32(&mut b, s + 12, 0x1000); // virtual address
        put32(&mut b, s + 16, 0x200); // raw size
        put32(&mut b, s + 20, 0x200); // raw offset
        let at = |rva: usize| rva - 0x1000 + 0x200;
        put32(&mut b, at(0x1000) + 12, 0x1100);
        put32(&mut b, at(0x1000) + 20 + 12, 0x1110);
        put32(&mut b, at(0x1080) + 4, 0x1130);
        for (rva, name) in [
            (0x1100, "KERNEL32.dll"),
            (0x1110, "VCRUNTIME140.dll"),
            (0x1130, "USER32.dll"),
        ] {
            b[at(rva)..at(rva) + name.len()].copy_from_slice(name.as_bytes());
        }
        b
    }

    #[test]
    fn lists_imports_then_delay_imports() {
        assert_eq!(
            dlls(&crafted()).unwrap(),
            ["KERNEL32.dll", "VCRUNTIME140.dll", "USER32.dll"]
        );
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let mut b = crafted();
        b[0x80] = b'X';
        assert_eq!(dlls(&b).unwrap_err(), "not a PE file");
        let mut b = crafted();
        put16(&mut b, 0x80 + 24, 0x10b);
        assert_eq!(dlls(&b).unwrap_err(), "not a 64-bit PE file");
        let mut b = crafted();
        put32(&mut b, 0x80 + 24 + 112 + 8, 0);
        put32(&mut b, 0x80 + 24 + 112 + 13 * 8, 0);
        assert_eq!(dlls(&b).unwrap_err(), "no imports found");
        let mut b = crafted();
        put32(&mut b, 0x80 + 24 + 112 + 8, 0x9000);
        assert_eq!(dlls(&b).unwrap_err(), "no section for RVA 36864");
        assert!(dlls(&crafted()[..0x90]).is_err());
        assert!(dlls(b"MZ").is_err());
    }
}
