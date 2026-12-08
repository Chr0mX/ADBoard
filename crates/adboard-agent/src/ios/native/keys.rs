//! Keyboard and button codes for the native iPhone backend: ASCII to USB HID keyboard usages, browser
//! (Android) keycodes to HID usages, and the hardware buttons.

/// HID Keyboard/Keypad usage for Left Shift.
pub const LEFT_SHIFT: u64 = 0xE1;

/// A hardware button as (usage page, usage code, hold ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    pub page: u64,
    pub code: u64,
    pub hold_ms: u64,
}

pub const HOME: Button = Button {
    page: 0x0C,
    code: 0x40,
    hold_ms: 80,
};
pub const POWER: Button = Button {
    page: 0x0C,
    code: 0x30,
    hold_ms: 200,
};
pub const VOLUME_UP: Button = Button {
    page: 0x0C,
    code: 0xE9,
    hold_ms: 80,
};
pub const VOLUME_DOWN: Button = Button {
    page: 0x0C,
    code: 0xEA,
    hold_ms: 80,
};

/// An ASCII character as a HID keyboard usage and whether Shift is needed (US layout).
pub fn ascii_to_usage(c: char) -> Option<(u64, bool)> {
    Some(match c {
        'a'..='z' => (0x04 + (c as u64 - 'a' as u64), false),
        'A'..='Z' => (0x04 + (c as u64 - 'A' as u64), true),
        '1'..='9' => (0x1E + (c as u64 - '1' as u64), false),
        '0' => (0x27, false),
        '\n' => (0x28, false),
        '\u{8}' => (0x2A, false),
        '\t' => (0x2B, false),
        ' ' => (0x2C, false),
        '!' => (0x1E, true),
        '@' => (0x1F, true),
        '#' => (0x20, true),
        '$' => (0x21, true),
        '%' => (0x22, true),
        '^' => (0x23, true),
        '&' => (0x24, true),
        '*' => (0x25, true),
        '(' => (0x26, true),
        ')' => (0x27, true),
        '-' => (0x2D, false),
        '_' => (0x2D, true),
        '=' => (0x2E, false),
        '+' => (0x2E, true),
        '[' => (0x2F, false),
        '{' => (0x2F, true),
        ']' => (0x30, false),
        '}' => (0x30, true),
        '\\' => (0x31, false),
        '|' => (0x31, true),
        ';' => (0x33, false),
        ':' => (0x33, true),
        '\'' => (0x34, false),
        '"' => (0x34, true),
        '`' => (0x35, false),
        '~' => (0x35, true),
        ',' => (0x36, false),
        '<' => (0x36, true),
        '.' => (0x37, false),
        '>' => (0x37, true),
        '/' => (0x38, false),
        '?' => (0x38, true),
        _ => return None,
    })
}

/// An Android keycode sent by the page's keyboard, as a HID usage. The page sends Android keycodes for every
/// iPhone, Android or not.
pub fn android_keycode_to_usage(keycode: u32) -> Option<u64> {
    Some(match keycode {
        29..=54 => 0x04 + u64::from(keycode - 29), // KEYCODE_A..KEYCODE_Z
        7 => 0x27,                                 // KEYCODE_0
        8..=16 => 0x1E + u64::from(keycode - 8),   // KEYCODE_1..KEYCODE_9
        66 | 160 => 0x28,                          // Enter, keypad Enter
        67 => 0x2A,                                // Backspace (DEL)
        61 => 0x2B,                                // Tab
        62 => 0x2C,                                // Space
        111 => 0x29,                               // Escape
        112 => 0x4C,                               // Forward delete
        19 => 0x52,                                // Up
        20 => 0x51,                                // Down
        21 => 0x50,                                // Left
        22 => 0x4F,                                // Right
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_shift() {
        assert_eq!(ascii_to_usage('a'), Some((0x04, false)));
        assert_eq!(ascii_to_usage('Z'), Some((0x1D, true)));
        assert_eq!(ascii_to_usage('1'), Some((0x1E, false)));
        assert_eq!(ascii_to_usage('0'), Some((0x27, false)));
        assert_eq!(ascii_to_usage('!'), Some((0x1E, true)));
        assert_eq!(ascii_to_usage('\n'), Some((0x28, false)));
        assert_eq!(ascii_to_usage('\u{8}'), Some((0x2A, false)));
        assert_eq!(ascii_to_usage('é'), None);
    }

    #[test]
    fn android_keycodes_map_to_hid() {
        assert_eq!(android_keycode_to_usage(29), Some(0x04), "A");
        assert_eq!(android_keycode_to_usage(54), Some(0x1D), "Z");
        assert_eq!(android_keycode_to_usage(7), Some(0x27), "0");
        assert_eq!(android_keycode_to_usage(8), Some(0x1E), "1");
        assert_eq!(android_keycode_to_usage(16), Some(0x26), "9");
        assert_eq!(android_keycode_to_usage(66), Some(0x28));
        assert_eq!(android_keycode_to_usage(67), Some(0x2A));
        assert_eq!(
            android_keycode_to_usage(4),
            None,
            "Back has no keyboard key"
        );
    }

    #[test]
    fn buttons_use_the_consumer_page() {
        for b in [HOME, POWER, VOLUME_UP, VOLUME_DOWN] {
            assert_eq!(b.page, 0x0C);
        }
        assert_ne!(VOLUME_UP.code, VOLUME_DOWN.code);
    }
}
