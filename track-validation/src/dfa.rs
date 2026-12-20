use crate::nfa::{InputChar, RegexNfa, State as NfaState};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
struct BuildingState {
    transitions: BTreeMap<InputChar, usize>,
    powerset_of: Vec<usize>,
}
#[derive(Debug)]
struct State {
    transitions: BTreeMap<InputChar, usize>,
}
impl From<BuildingState> for State {
    fn from(value: BuildingState) -> Self {
        Self {
            transitions: value.transitions,
        }
    }
}

#[derive(Debug)]
struct RegexDfa {
    states: Box<[State]>,
}
impl RegexDfa {
    pub fn estimated_size(&self) -> usize {
        self.states.iter().fold(0usize, |accu, st| {
            accu.saturating_add(std::mem::size_of_val(st))
                .saturating_add(st.transitions.len().saturating_mul(
                    std::mem::size_of::<InputChar>().saturating_add(std::mem::size_of::<usize>()),
                ))
        })
    }
}

impl From<RegexNfa> for RegexDfa {
    fn from(value: RegexNfa) -> Self {
        let mut states = vec![BuildingState {
            transitions: BTreeMap::new(),
            powerset_of: vec![0],
        }];

        construct_dfa(&value.states, &mut states, &[0], 0);
        let mut states: Vec<_> = states.into_iter().map(State::from).collect();
        minimize_dfa(&mut states);

        Self {
            states: states.into_boxed_slice(),
        }
    }
}

fn insert_or_get(state_set: &[usize], dfa_states: &mut Vec<BuildingState>) -> usize {
    if let Some((idx, _)) = dfa_states
        .iter()
        .enumerate()
        .find(|(_idx, state)| state.powerset_of == state_set)
    {
        idx
    } else {
        dfa_states.push(BuildingState {
            transitions: BTreeMap::new(),
            powerset_of: state_set.into(),
        });
        dfa_states.len().saturating_sub(1)
    }
}

fn construct_dfa(
    nfa_states: &[NfaState],
    dfa_states: &mut Vec<BuildingState>,
    nfa_at: &[usize], // indices of which state(s) we are "at" right now
    dfa_at: usize,
) {
    if !dfa_states[dfa_at].transitions.is_empty() {
        return;
    }

    let mut powerset_map: BTreeMap<InputChar, Vec<usize>> = BTreeMap::new();
    // construct powerset of states this can go to from "here"
    for n_i in nfa_at {
        for (input, next_states) in &nfa_states[*n_i].transitions {
            if let Some(thing) = powerset_map.get_mut(input) {
                thing.extend(next_states);
            } else {
                powerset_map.insert(*input, next_states.clone());
            }
        }
    }
    let powerset_map: BTreeMap<_, _> = powerset_map
        .into_iter()
        .map(|(k, mut v)| {
            v.sort_unstable();
            (k, v)
        })
        .collect();
    // now powerset contains a unique char -> states mapping
    let mut non_visited = vec![];
    for (input, target_states) in powerset_map {
        let target_idx = insert_or_get(&target_states, dfa_states);

        dfa_states[dfa_at].transitions.insert(input, target_idx);
        non_visited.push((target_states, target_idx));
    }
    for (states, idx) in non_visited {
        construct_dfa(nfa_states, dfa_states, &states, idx);
    }
}
fn minimize_dfa(states: &mut Vec<State>) {
    ();
}

#[cfg(test)]
mod test {
    #[test]
    fn mini_dfa() {
        let rx =
            "((E*R+)?S?F?)?I(Z|(LA*(Z|LN|LA*(Z|L?N|L?J((C|G(C|KC?))|(VL(J(C|G(C|KC?))|N)))))))";
        let nfa = crate::Regex::new(rx).expect("regex invalid");
        let states = nfa.nfa.states.len();
        let est_sz = nfa.estimated_mem_size();
        let dfa = super::RegexDfa::from(nfa.nfa);
        panic!(
            "Stats: {} states, {} bytes vs {} states {} bytes for the nfa",
            dfa.states.len(),
            dfa.estimated_size(),
            states,
            est_sz
        );
    }
}
