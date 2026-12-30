//! Records of solve results in `bench/results/`, one line a solve: its name,
//! iterations, exploitability and a hash of the strategies, EVs and reach it
//! reported. A test fails when a solve no longer matches its line.
//! `CHOP_SOLVER_RECORD=1` writes the lines instead of checking them.
#![allow(dead_code)]

use chop_solver::preflop::{deep::DeepSolution, PreflopSolution};
use chop_solver::shove::ShoveSolution;
use chop_solver::solve::{NodeReport, RootValue, Solution};
use chop_solver::three::solve::ThreeSolution;
use std::fmt::Write;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/bench/results");

/// 64-bit FNV-1a, over the exact bits of each number.
struct Hash(u64);

impl Hash {
    fn new() -> Hash {
        Hash(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn number(&mut self, x: f64) {
        self.bytes(&x.to_bits().to_le_bytes());
    }

    fn text(&mut self, text: &str) {
        self.number(text.len() as f64);
        self.bytes(text.as_bytes());
    }

    fn maybe(&mut self, x: Option<f32>) {
        self.number(x.is_some() as u8 as f64);
        self.number(x.unwrap_or(0.0) as f64);
    }

    fn nodes(&mut self, nodes: &[NodeReport]) {
        self.number(nodes.len() as f64);
        for node in nodes {
            self.text(&node.line.join("/"));
            self.number(node.player as f64);
            self.number(node.opponent_reach as f64);
            for action in &node.actions {
                self.text(&format!("{:?}", action.kind));
                self.number(action.amount as f64);
            }
            for combo in &node.combos {
                self.text(&combo.cards);
                self.number(combo.weight as f64);
                self.number(combo.reach as f64);
                combo.strategy.iter().for_each(|x| self.number(*x as f64));
                combo.ev.iter().for_each(|x| self.maybe(*x));
            }
        }
    }

    fn values(&mut self, values: &[RootValue]) {
        for value in values {
            self.text(&value.cards);
            self.number(value.weight as f64);
            self.maybe(value.ev);
        }
    }
}

/// A solve that can be put on a line.
pub trait Results {
    fn line(&self) -> String;
}

fn line(iterations: u32, exploitability: f64, hash: Hash) -> String {
    format!("{iterations} {exploitability:.6} {:016x}", hash.0)
}

impl Results for Solution {
    fn line(&self) -> String {
        let mut hash = Hash::new();
        hash.number(self.exploitability_pct);
        hash.nodes(&self.nodes);
        self.root_values.iter().flatten().for_each(|v| hash.values(v));
        line(self.iterations, self.exploitability_pct, hash)
    }
}

impl Results for ThreeSolution {
    fn line(&self) -> String {
        let mut hash = Hash::new();
        self.gains_pct.iter().for_each(|x| hash.number(*x));
        self.values.iter().for_each(|x| hash.number(*x));
        hash.nodes(&self.nodes);
        line(self.iterations, self.exploitability_pct, hash)
    }
}

impl Results for PreflopSolution {
    fn line(&self) -> String {
        let mut hash = Hash::new();
        hash.number(self.exploitability_pct);
        hash.nodes(&self.nodes);
        line(self.iterations, self.exploitability_pct, hash)
    }
}

impl Results for DeepSolution {
    fn line(&self) -> String {
        let mut hash = Hash::new();
        hash.number(self.exploitability_pct);
        hash.nodes(&self.nodes);
        for leaf in &self.leaves {
            hash.text(leaf.name);
            hash.number(leaf.reach as f64);
            hash.text(&leaf.opener_range);
            hash.text(&leaf.responder_range);
            hash.maybe(leaf.value_sum);
        }
        line(self.iterations, self.exploitability_pct, hash)
    }
}

impl Results for ShoveSolution {
    fn line(&self) -> String {
        let mut hash = Hash::new();
        hash.number(self.exploitability_pct);
        self.gains.iter().for_each(|x| hash.number(*x));
        for r in &self.shove {
            hash.text(&r.hand);
            [r.shove, r.fold_ev, r.shove_ev]
                .iter()
                .for_each(|x| hash.number(*x));
        }
        for r in &self.call {
            hash.text(&r.hand);
            hash.number(r.call);
            hash.number(r.fold_ev);
            for x in [r.call_ev, r.win, r.tie] {
                hash.number(x.is_some() as u8 as f64);
                hash.number(x.unwrap_or(0.0));
            }
        }
        line(self.iterations, self.exploitability_pct, hash)
    }
}

/// The solves of one file in `bench/results/`.
pub struct Record {
    file: String,
    text: String,
}

impl Record {
    pub fn new(name: &str) -> Record {
        Record {
            file: format!("{DIR}/{name}.txt"),
            text: String::new(),
        }
    }

    pub fn add(&mut self, name: &str, solution: &impl Results) {
        writeln!(self.text, "{name} {}", solution.line()).unwrap();
    }

    /// Compares the solves with the file, or writes it when recording.
    pub fn check(self) {
        let Record { file, text } = self;
        if std::env::var_os("CHOP_SOLVER_RECORD").is_some() {
            return std::fs::write(&file, text).unwrap();
        }
        let Ok(stored) = std::fs::read_to_string(&file) else {
            panic!("no record at {file}. The results are:\n{text}");
        };
        if stored == text {
            return;
        }
        let mut moved = String::new();
        for new in text.lines().filter(|l| !stored.lines().any(|s| s == *l)) {
            let name = new.split(' ').next();
            let old = stored.lines().find(|s| s.split(' ').next() == name);
            writeln!(moved, "  was {}\n  now {new}", old.unwrap_or("not recorded")).unwrap();
        }
        panic!(
            "results moved from {file}\n{moved}\
             Every stored solve made with this crate is out of date if this ships. If that is meant,\n\
             record the new results as CONTRIBUTING.md describes. All of them now:\n{text}"
        );
    }
}
