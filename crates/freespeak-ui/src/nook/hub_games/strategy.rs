//! Personalities choose from the same controls as the player, once per accepted move.
use super::{Board, GATES};
use crate::lang::t;

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct Player {
    // Hertz remembers the last signal reading, just as a player at the dial can.
    tuning: Option<(u8, i8)>,
}

impl Player {
    pub fn style(board: &Board) -> &'static str {
        use Board::*;
        match board {
            Echo { .. } => t("Echo answers the next beat of your phrase."),
            Parcel { .. } => t("Parcel trims the wing against the wind."),
            Wick { .. } => t("Wick listens halfway between the last two bells."),
            Smudge { .. } => t("Smudge draws the loop before adding its tail."),
            Fader { .. } => t("Fader builds the kick track before filling in hats."),
            Bonus { .. } => t("Bonus takes a lit ramp whenever the score leaves room."),
            Stub { .. } => t("Stub saves the express ride for a stamped ticket."),
            Dewey { .. } => t("Dewey pours a full leaf before fetching more water."),
            Lyra { .. } => t("Lyra looks for the longest leap that leaves a path home."),
            Hertz { .. } => t("Hertz sweeps through static, then follows the melody."),
            Cinder { .. } => t("Cinder turns the paler side toward the coals."),
            Riffle { .. } => t("Riffle saves power at still pools and takes long skips."),
            Purl { .. } => t("Purl scouts for a key and shields the way across."),
            Fetch { .. } => t("Your companion rolls the ribbon within reach."),
        }
    }

    pub fn choose(&mut self, board: &Board) -> usize {
        use Board::*;
        match *board {
            Echo {
                phrase,
                beat,
                covered,
            } => {
                if covered {
                    phrase[beat]
                } else {
                    0
                }
            }
            Parcel { lane, gate } => {
                let (wind, goal) = GATES[gate];
                [1, 0, 2]
                    .into_iter()
                    .min_by_key(|&i| ((lane + i as i8 - 1 + wind).clamp(0, 2) - goal).abs())
                    .unwrap()
            }
            Wick { .. } => 1,
            Smudge { at, lines } => {
                let edges = [(0, 1, 1), (1, 2, 2), (2, 0, 4), (0, 3, 8)];
                edges
                    .into_iter()
                    .filter(|&(_, _, bit)| lines & bit == 0)
                    .find_map(|(a, b, _)| {
                        if at == a {
                            Some(b)
                        } else if at == b {
                            Some(a)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0)
            }
            Fader { bass, hat } => {
                if bass < 2 {
                    0
                } else if bass > 2 {
                    2
                } else if hat != 3 {
                    1
                } else {
                    0
                }
            }
            Bonus { points, combo } => {
                let room = 11 - points;
                if combo && (room == 4 || room >= 6) {
                    2
                } else if room == 3 || room == 5 {
                    1
                } else {
                    0
                }
            }
            Stub { station, stamped } => {
                if station == 1 && !stamped {
                    2
                } else if stamped && (station + 2) % 4 == 3 {
                    1
                } else {
                    0
                }
            }
            Dewey { leaf, jar } => {
                if leaf == 0 {
                    0
                } else if jar == 3 {
                    2
                } else {
                    1
                }
            }
            Lyra { star, lit } => {
                if constellation(star, lit, 2) {
                    1
                } else {
                    0
                }
            }
            Hertz { dial, station } => {
                // The strategy receives only the four audible bands, never the station number.
                let strength = 3 - (dial - station).unsigned_abs().min(3);
                if strength == 3 {
                    return 3;
                }
                let (previous, mut direction) = self.tuning.unwrap_or((0, 1));
                if strength < previous {
                    direction = -direction;
                }
                self.tuning = Some((strength, direction));
                if strength == 0 {
                    2
                } else if direction > 0 {
                    1
                } else {
                    0
                }
            }
            Cinder { toast, side } => {
                if toast == [2, 2] {
                    2
                } else if toast[side] > toast[1 - side] {
                    1
                } else {
                    0
                }
            }
            Riffle { ripple, power } => {
                if ripple % 2 == 0 && power <= 2 && power < 6 - ripple {
                    2
                } else if power >= 2 && ripple <= 4 {
                    1
                } else {
                    0
                }
            }
            Purl { room, .. } => room,
            Fetch { distance } => {
                if distance == 3 {
                    2
                } else if distance == 1 {
                    1
                } else {
                    0
                }
            }
        }
    }
}

// At most four unlit stars. Reserve Moon for the final landing.
fn constellation(star: usize, lit: u8, steps: usize) -> bool {
    let next = (star + steps) % 5;
    if lit & (1 << next) != 0 {
        return false;
    }
    if next == 4 {
        return lit.count_ones() == 4;
    }
    let lit = lit | (1 << next);
    constellation(next, lit, 2) || constellation(next, lit, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    #[test]
    fn every_pair_can_finish_a_round_without_an_extra_player_move() {
        for resident in &super::super::super::RESIDENTS {
            for seed in 0..12 {
                let mut queue =
                    VecDeque::from([(Board::new(resident.id, seed), Player::default())]);
                let mut seen = HashSet::new();
                let mut solved = false;
                while let Some((board, mind)) = queue.pop_front() {
                    if !seen.insert((board.clone(), mind.clone())) {
                        continue;
                    }
                    for i in 0..board.controls().len() {
                        let mut next = board.clone();
                        if next.turn(i).0 {
                            solved = true;
                            break;
                        }
                        if next == board {
                            continue;
                        }
                        let mut partner = mind.clone();
                        let reply = partner.choose(&next);
                        assert!(reply < next.controls().len());
                        if next.turn(reply).0 {
                            solved = true;
                            break;
                        }
                        queue.push_back((next, partner));
                    }
                    if solved {
                        break;
                    }
                }
                assert!(solved, "{} seed {}", resident.name, seed);
            }
        }
    }
}
