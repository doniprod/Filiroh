//! Débit utile d'un seul flux, mesuré avec l'horloge monotone. Les positions
//! restent absolues pour la jauge, mais seuls leurs écarts comptent ici.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct Rate {
    samples: VecDeque<(Instant, u64)>,
}

impl Rate {
    // Le premier point est la reprise. La même position, annoncée à l'ouverture
    // du flux utile, écarte le temps d'attente et la vérification de la source.
    // Le rapporteur des transferts échantillonne au plus tous les 100 ms.
    pub(crate) fn record(&mut self, now: Instant, position: u64) {
        if self
            .samples
            .back()
            .is_some_and(|&(_, last)| position <= last)
        {
            self.samples.clear();
        }
        self.samples.push_back((now, position));
        while self.samples.len() > 2 && now.saturating_duration_since(self.samples[1].0) >= WINDOW {
            self.samples.pop_front();
        }
    }

    pub(crate) fn bytes_per_second(&self, now: Instant) -> Option<u64> {
        if self.samples.len() < 2 {
            return None;
        }
        let &(last, total) = self.samples.back()?;
        if now.saturating_duration_since(last) >= WINDOW {
            return Some(0);
        }
        // Garder le résultat stable entre deux mesures rapprochées pour ne
        // pas invalider inutilement le cache d'affichage.
        let end = if now.saturating_duration_since(last) < Duration::from_millis(100) {
            last
        } else {
            now
        };
        let start = self
            .samples
            .iter()
            .position(|&(t, _)| end.saturating_duration_since(t) < WINDOW)?;
        let (at, base) = self.samples[start];
        let mut elapsed = end.saturating_duration_since(at);
        let mut bytes = (total - base) as f64;
        if start > 0 {
            // Le début de fenêtre tombe entre deux mesures. Ne répartir que
            // la fraction d'octets appartenant encore aux deux dernières secondes.
            let (before, old) = self.samples[start - 1];
            bytes += (base - old) as f64 * (WINDOW - elapsed).as_secs_f64()
                / at.duration_since(before).as_secs_f64();
            elapsed = WINDOW;
        }
        (!elapsed.is_zero()).then(|| (bytes / elapsed.as_secs_f64()).round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_resume_offset_hashing_pauses_and_restarts() {
        let mut rate = Rate::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let offset = 12_u64 << 30;
        rate.record(start, offset);
        assert_eq!(rate.bytes_per_second(at(500)), None);
        rate.record(at(10_000), offset);
        assert_eq!(rate.bytes_per_second(at(10_000)), None);
        rate.record(at(10_500), offset + 1_024);
        assert_eq!(rate.bytes_per_second(at(10_500)), Some(2_048));
        assert_eq!(rate.bytes_per_second(at(11_000)), Some(1_024));
        assert_eq!(rate.bytes_per_second(at(12_500)), Some(0));
        rate.record(at(13_000), 300);
        assert_eq!(rate.bytes_per_second(at(13_000)), None);
        rate.record(at(14_000), 600);
        assert_eq!(rate.bytes_per_second(at(14_000)), Some(300));
    }

    #[test]
    fn rolling_window_removes_earlier_bursts() {
        let mut rate = Rate::default();
        let start = Instant::now();
        rate.record(start, 0);
        rate.record(start + Duration::from_secs(1), 5_000_000);
        for i in 1..=100 {
            let t = start + Duration::from_millis(1000 + i * 150);
            rate.record(t, 5_000_000 + i * 1500);
            if i >= 14 {
                assert_eq!(rate.bytes_per_second(t), Some(10_000));
            }
        }
        assert!(rate.samples.len() <= 16);
    }
}
