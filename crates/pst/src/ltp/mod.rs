// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The lists, tables and properties layer ([MS-PST] 2.3): heap-on-node, BTH, property
//! contexts and table contexts on top of the nodes of the NDB layer.

pub(crate) mod bth;
pub(crate) mod heap;
pub(crate) mod node;
pub(crate) mod pc;
pub mod prop_type;
pub(crate) mod tc;
pub(crate) mod value;

#[cfg(test)]
pub(crate) mod samples;

pub use pc::Properties;
pub use tc::{Column, Row, Table};
pub use value::PropertyValue;
