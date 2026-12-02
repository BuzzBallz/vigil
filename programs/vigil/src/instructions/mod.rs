//! One module per instruction: its accounts and its handler.

pub mod defund;
pub mod fund_trade;
pub mod hedge_order;
pub mod init_pool;
pub mod link_phoenix;
pub mod move_from_hedge;
pub mod move_to_hedge;
pub mod open_margin_account;
pub mod revoke_delegate;

pub use defund::*;
pub use fund_trade::*;
pub use hedge_order::*;
pub use init_pool::*;
pub use link_phoenix::*;
pub use move_from_hedge::*;
pub use move_to_hedge::*;
pub use open_margin_account::*;
pub use revoke_delegate::*;
