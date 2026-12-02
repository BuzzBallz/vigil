//! One module per instruction (or per shared account struct): its accounts and its handlers.

pub mod asset_admin;
pub mod borrowing;
pub mod calendar;
pub mod cash;
pub mod collateral;
pub mod init_pool;
pub mod lender;
pub mod link_phoenix;
pub mod migrate_margin_account;
pub mod open_margin_account;
pub mod pool_admin;
pub mod rebalance_hedge;
pub mod revoke_delegate;
pub mod valuation;
pub mod view_health;

pub use asset_admin::*;
pub use borrowing::*;
pub use calendar::*;
pub use cash::*;
pub use collateral::*;
pub use init_pool::*;
pub use lender::*;
pub use link_phoenix::*;
pub use migrate_margin_account::*;
pub use open_margin_account::*;
pub use pool_admin::*;
pub use rebalance_hedge::*;
pub use revoke_delegate::*;
pub use valuation::*;
pub use view_health::*;
