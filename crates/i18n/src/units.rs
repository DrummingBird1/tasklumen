//! Numbers with their unit, in the way of one language (`system.md` 16).

const MB: f64 = 1024. * 1024.;

/// How numbers look in a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    English,
}

impl Units {
    /// From 1,000 MB on, in GB with one decimal.
    pub fn bytes(self, bytes: u64) -> String {
        let mb = bytes as f64 / MB;
        if mb >= 999.5 {
            format!("{:.1} GB", mb / 1024.)
        } else if mb >= 1. {
            format!("{mb:.0} MB")
        } else {
            format!("{:.0} KB", (bytes as f64 / 1024.).ceil())
        }
    }

    /// Bytes per second.
    pub fn speed(self, speed: f32) -> String {
        format!("{}/s", self.bytes(speed.max(0.) as u64))
    }

    /// Bits per second, as Windows shows the speed of a network.
    pub fn bits(self, bits: f32) -> String {
        let bits = f64::from(bits.max(0.));
        let (value, unit) = if bits >= 999.5e6 {
            (bits / 1e9, "Gbps")
        } else if bits >= 999.5e3 {
            (bits / 1e6, "Mbps")
        } else {
            (bits / 1e3, "Kbps")
        };
        if value < 9.95 {
            format!("{value:.1} {unit}")
        } else {
            format!("{value:.0} {unit}")
        }
    }

    /// A share from 0 to 1.
    pub fn share(self, share: f32) -> String {
        format!("{:.0}%", f64::from(share) * 100.)
    }

    /// Milliseconds.
    pub fn latency(self, ms: f32) -> String {
        if ms < 9.95 {
            format!("{ms:.1} ms")
        } else {
            format!("{ms:.0} ms")
        }
    }
}
