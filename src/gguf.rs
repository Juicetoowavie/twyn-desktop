//! Just enough of a GGUF model file's header to know what each token of context costs in
//! memory, so Twyn can give every machine the longest conversation it can hold.
use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

/// The model facts that decide how much memory context takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The longest context the model was trained for.
    pub max_context: u64,
    /// Layers that keep a key/value cache (hybrid models skip it on most layers).
    pub attention_layers: u64,
    /// Key/value heads per layer, and the size of each key and value.
    pub kv_heads: u64,
    pub key_len: u64,
    pub value_len: u64,
}

impl Shape {
    /// Bytes of cache each token of context needs, at `bytes_per_value` (2 for full precision,
    /// about 1.06 for 8-bit).
    pub fn bytes_per_token(&self, bytes_per_value: f64) -> f64 {
        (self.attention_layers * self.kv_heads * (self.key_len + self.value_len)) as f64
            * bytes_per_value
    }
}

#[derive(Debug, Clone)]
enum Val {
    Int(u64),
    Ints(Vec<u64>),
    Str(String),
    Other,
}

/// Read a model's shape from its header (the first part of a split model holds it).
pub fn shape(path: &Path) -> Option<Shape> {
    let meta = read(path).ok()?;
    let int = |k: &str| match meta.get(k) {
        Some(Val::Int(v)) => Some(*v),
        // Per-layer lists: the largest value is the safe one for budgeting.
        Some(Val::Ints(v)) => v.iter().copied().max(),
        _ => None,
    };
    let Some(Val::Str(arch)) = meta.get("general.architecture") else {
        return None;
    };
    let key = |k: &str| format!("{arch}.{k}");
    let layers = int(&key("block_count"))?;
    let heads = int(&key("attention.head_count")).unwrap_or(1).max(1);
    let embedding = int(&key("embedding_length")).unwrap_or(0);
    let head_len = embedding / heads;
    // Hybrid models (linear attention mixed with full attention) cache only every Nth layer.
    let attention_layers = match int(&key("full_attention_interval")) {
        Some(n) if n > 1 => layers.div_ceil(n),
        _ => layers,
    };
    Some(Shape {
        max_context: int(&key("context_length")).unwrap_or(4096),
        attention_layers,
        kv_heads: int(&key("attention.head_count_kv")).unwrap_or(heads),
        key_len: int(&key("attention.key_length")).unwrap_or(head_len),
        value_len: int(&key("attention.value_length")).unwrap_or(head_len),
    })
}

fn read(path: &Path) -> std::io::Result<HashMap<String, Val>> {
    let mut r = BufReader::new(File::open(path)?);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return Err(std::io::Error::other("not a GGUF file"));
    }
    let _version = u32_(&mut r)?;
    let _tensors = u64_(&mut r)?;
    let count = u64_(&mut r)?;
    let mut out = HashMap::new();
    for _ in 0..count.min(100_000) {
        let key = string(&mut r)?;
        let kind = u32_(&mut r)?;
        out.insert(key, value(&mut r, kind)?);
    }
    Ok(out)
}

fn value(r: &mut impl Read, kind: u32) -> std::io::Result<Val> {
    Ok(match kind {
        0 | 1 | 7 => Val::Int(u8_(r)? as u64),
        2 | 3 => Val::Int(u16::from_le_bytes(bytes::<2>(r)?) as u64),
        4 | 5 => Val::Int(u32_(r)? as u64),
        10 | 11 => Val::Int(u64_(r)?),
        6 => {
            bytes::<4>(r)?;
            Val::Other
        }
        12 => {
            bytes::<8>(r)?;
            Val::Other
        }
        8 => Val::Str(string(r)?),
        9 => {
            let inner = u32_(r)?;
            let n = u64_(r)?;
            let mut ints = vec![];
            for _ in 0..n {
                match value(r, inner)? {
                    Val::Int(v) => ints.push(v),
                    _ => continue,
                }
            }
            if ints.is_empty() {
                Val::Other
            } else {
                Val::Ints(ints)
            }
        }
        _ => return Err(std::io::Error::other("unknown GGUF value type")),
    })
}

fn bytes<const N: usize>(r: &mut impl Read) -> std::io::Result<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn u8_(r: &mut impl Read) -> std::io::Result<u8> {
    Ok(bytes::<1>(r)?[0])
}
fn u32_(r: &mut impl Read) -> std::io::Result<u32> {
    Ok(u32::from_le_bytes(bytes::<4>(r)?))
}
fn u64_(r: &mut impl Read) -> std::io::Result<u64> {
    Ok(u64::from_le_bytes(bytes::<8>(r)?))
}
fn string(r: &mut impl Read) -> std::io::Result<String> {
    let n = u64_(r)?;
    if n > 1 << 26 {
        return Err(std::io::Error::other("oversized GGUF string"));
    }
    let mut b = vec![0u8; n as usize];
    r.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

#[test]
fn reads_a_written_header() {
    // A tiny hand-built header: architecture, layers, heads, context and a per-layer list.
    let mut f = Vec::new();
    f.extend_from_slice(b"GGUF");
    f.extend_from_slice(&3u32.to_le_bytes());
    f.extend_from_slice(&0u64.to_le_bytes());
    f.extend_from_slice(&6u64.to_le_bytes());
    let s = |f: &mut Vec<u8>, t: &str| {
        f.extend_from_slice(&(t.len() as u64).to_le_bytes());
        f.extend_from_slice(t.as_bytes());
    };
    let kv_u32 = |f: &mut Vec<u8>, k: &str, v: u32| {
        s(f, k);
        f.extend_from_slice(&4u32.to_le_bytes());
        f.extend_from_slice(&v.to_le_bytes());
    };
    s(&mut f, "general.architecture");
    f.extend_from_slice(&8u32.to_le_bytes());
    s(&mut f, "demo");
    kv_u32(&mut f, "demo.block_count", 28);
    kv_u32(&mut f, "demo.attention.head_count", 16);
    kv_u32(&mut f, "demo.embedding_length", 2048);
    kv_u32(&mut f, "demo.context_length", 40960);
    s(&mut f, "demo.attention.head_count_kv");
    f.extend_from_slice(&9u32.to_le_bytes());
    f.extend_from_slice(&4u32.to_le_bytes());
    f.extend_from_slice(&2u64.to_le_bytes());
    f.extend_from_slice(&8u32.to_le_bytes());
    f.extend_from_slice(&4u32.to_le_bytes());
    let path = std::env::temp_dir().join(format!("twyn-gguf-{}.gguf", std::process::id()));
    std::fs::write(&path, f).unwrap();
    let shape = shape(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        shape,
        Shape {
            max_context: 40960,
            attention_layers: 28,
            kv_heads: 8,
            key_len: 128,
            value_len: 128
        }
    );
    // 28 layers × 8 heads × (128 + 128) values at 2 bytes: about 112 KB a token.
    assert_eq!(shape.bytes_per_token(2.0), 114_688.0);
}
