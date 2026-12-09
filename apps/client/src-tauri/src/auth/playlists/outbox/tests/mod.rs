use super::*;
use crate::auth::sync_snapshot::open_database;
use crate::auth::{Role, Status, User};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};
use zeroize::Zeroizing;

mod availability;
mod batch;
mod creation;
mod receipts;
mod removal;
mod rename;
mod replay;
