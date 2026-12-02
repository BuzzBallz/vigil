//! One module per instruction: its accounts and its handler.

pub mod asset_admin;
pub mod calendar;
pub mod collateral;
pub mod defund;
pub mod fund_trade;
pub mod hedge_order;
pub mod init_pool;
pub mod lender;
pub mod link_phoenix;
pub mod migrate_margin_account;
pub mod move_from_hedge;
pub mod move_to_hedge;
pub mod open_margin_account;
pub mod pool_admin;
pub mod revoke_delegate;
pub mod valuation;

pub use asset_admin::*;
pub use calendar::*;
pub use collateral::*;
pub use defund::*;
pub use fund_trade::*;
pub use hedge_order::*;
pub use init_pool::*;
pub use lender::*;
pub use link_phoenix::*;
pub use migrate_margin_account::*;
pub use move_from_hedge::*;
pub use move_to_hedge::*;
pub use open_margin_account::*;
pub use pool_admin::*;
pub use revoke_delegate::*;
pub use valuation::*;
