//! One module per instruction (or per shared account struct): its accounts and its handlers.

pub mod asset_admin;
pub mod borrowing;
pub mod calendar;
pub mod cash;
pub mod collateral;
pub mod hedge_funding;
pub mod hedge_order;
pub mod init_pool;
pub mod lender;
pub mod link_phoenix;
pub mod migrate_margin_account;
pub mod open_margin_account;
pub mod pool_admin;
pub mod revoke_delegate;
pub mod valuation;
pub mod view_health;

pub use asset_admin::*;
pub use borrowing::*;
pub use calendar::*;
pub use cash::*;
pub use collateral::*;
pub use hedge_funding::*;
pub use hedge_order::*;
pub use init_pool::*;
pub use lender::*;
pub use link_phoenix::*;
pub use migrate_margin_account::*;
pub use open_margin_account::*;
pub use pool_admin::*;
pub use revoke_delegate::*;
pub use valuation::*;
pub use view_health::*;
