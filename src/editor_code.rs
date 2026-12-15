// Each integer starts with a clear high bit. Continuation bytes have that bit set.
// The stream decodes in both directions without a separate index for every line.
pub(crate) fn put(code: &mut Vec<u8>, mut value: usize) {
    code.push((value & 127) as u8);
    value >>= 7;
    while value != 0 {
        code.push((value as u8 & 127) | 128);
        value >>= 7;
    }
}
pub(crate) fn get(code: &[u8], cursor: &mut usize) -> usize {
    let mut value = code[*cursor] as usize;
    *cursor += 1;
    let mut shift = 7;
    while *cursor < code.len() && code[*cursor] & 128 != 0 {
        value |= (code[*cursor] as usize & 127) << shift;
        *cursor += 1;
        shift += 7;
    }
    value
}
pub(crate) fn back(code: &[u8], cursor: &mut usize) -> usize {
    *cursor -= 1;
    let mut byte = code[*cursor];
    let mut value = (byte & 127) as usize;
    while byte & 128 != 0 {
        *cursor -= 1;
        byte = code[*cursor];
        value = (value << 7) | (byte & 127) as usize;
    }
    value
}
