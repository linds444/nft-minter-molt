use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, Transfer};

declare_id!("3ZwBXi1WTWBiTNrwtsEUHG85kbJ7FUhLRG8J6KhAas37");

#[program]
pub mod cpmm_amm {
    use super::*;

    pub fn initialize_pool(
        ctx: Context<InitializePool>,
        fee_basis_points: u16,
    ) -> Result<()> {
        let pool = &mut ctx.accounts.amm_pool;
        pool.token_0 = ctx.accounts.pool_token_0.key();
        pool.token_1 = ctx.accounts.pool_token_1.key();
        pool.lp_mint = ctx.accounts.lp_mint.key();
        pool.fee_basis_points = fee_basis_points;
        pool.bump = ctx.bumps.amm_pool;
        Ok(())
    }

    pub fn add_liquidity(
        ctx: Context<AddLiquidity>,
        amount_0: u64,
        amount_1: u64,
        min_lp_out: u64,
    ) -> Result<()> {
        if amount_0 == 0 || amount_1 == 0 {
            return err!(AmmError::ZeroAmount);
        }

        let reserve_0 = ctx.accounts.pool_token_0.amount;
        let reserve_1 = ctx.accounts.pool_token_1.amount;
        let lp_supply = ctx.accounts.lp_mint.supply;

        let lp_amount = if lp_supply == 0 {
            // Initial liquidity uses geometric mean
            let amount = (amount_0 as u128)
                .checked_mul(amount_1 as u128)
                .unwrap();
            let sqrt = approximate_sqrt(amount) as u64;
            // Lock a small amount of initial LP conceptually
            require!(sqrt > 1000, AmmError::InsufficientInitialLiquidity);
            sqrt - 1000
        } else {
            let share_0 = (amount_0 as u128)
                .checked_mul(lp_supply as u128)
                .unwrap()
                .checked_div(reserve_0 as u128)
                .unwrap() as u64;
            let share_1 = (amount_1 as u128)
                .checked_mul(lp_supply as u128)
                .unwrap()
                .checked_div(reserve_1 as u128)
                .unwrap() as u64;
            std::cmp::min(share_0, share_1)
        };

        require!(lp_amount >= min_lp_out, AmmError::SlippageExceeded);

        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.user_token_0.to_account_info(),
                    to: ctx.accounts.pool_token_0.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_0,
        )?;

        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.user_token_1.to_account_info(),
                    to: ctx.accounts.pool_token_1.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_1,
        )?;

        let seeds = &[b"amm_pool".as_ref(), &[ctx.accounts.amm_pool.bump]];
        let signer = &[&seeds[..]];

        token::mint_to(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                token::MintTo {
                    mint: ctx.accounts.lp_mint.to_account_info(),
                    to: ctx.accounts.user_lp.to_account_info(),
                    authority: ctx.accounts.amm_pool.to_account_info(),
                },
                signer,
            ),
            lp_amount,
        )?;

        Ok(())
    }

    pub fn swap(
        ctx: Context<Swap>,
        amount_in: u64,
        min_amount_out: u64,
        swap_zero_for_one: bool,
    ) -> Result<()> {
        let pool = &ctx.accounts.amm_pool;
        require!(amount_in > 0, AmmError::ZeroAmount);

        let (reserve_in, reserve_out, user_in, pool_in, user_out, pool_out) = if swap_zero_for_one {
            (
                ctx.accounts.pool_token_0.amount,
                ctx.accounts.pool_token_1.amount,
                &ctx.accounts.user_token_0,
                &ctx.accounts.pool_token_0,
                &ctx.accounts.user_token_1,
                &ctx.accounts.pool_token_1,
            )
        } else {
            (
                ctx.accounts.pool_token_1.amount,
                ctx.accounts.pool_token_0.amount,
                &ctx.accounts.user_token_1,
                &ctx.accounts.pool_token_1,
                &ctx.accounts.user_token_0,
                &ctx.accounts.pool_token_0,
            )
        };

        // Fee deduction
        let amount_in_with_fee = (amount_in as u128)
            .checked_mul((10000 - pool.fee_basis_points) as u128)
            .unwrap();

        let numerator = amount_in_with_fee.checked_mul(reserve_out as u128).unwrap();
        let denominator = (reserve_in as u128)
            .checked_mul(10000)
            .unwrap()
            .checked_add(amount_in_with_fee)
            .unwrap();

        let amount_out = numerator.checked_div(denominator).unwrap() as u64;

        require!(amount_out >= min_amount_out, AmmError::SlippageExceeded);

        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: user_in.to_account_info(),
                    to: pool_in.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_in,
        )?;

        let seeds = &[b"amm_pool".as_ref(), &[pool.bump]];
        let signer = &[&seeds[..]];

        token::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: pool_out.to_account_info(),
                    to: user_out.to_account_info(),
                    authority: ctx.accounts.amm_pool.to_account_info(),
                },
                signer,
            ),
            amount_out,
        )?;

        Ok(())
    }
}

// Account structs

#[derive(Accounts)]
pub struct InitializePool<'info> {
    #[account(
        init,
        payer = user,
        space = 8 + AmmPool::INIT_SPACE,
        seeds = [b"amm_pool"],
        bump
    )]
    pub amm_pool: Account<'info, AmmPool>,
    
    pub token_0_mint: Account<'info, Mint>,
    pub token_1_mint: Account<'info, Mint>,
    
    #[account(
        init,
        payer = user,
        token::mint = token_0_mint,
        token::authority = amm_pool
    )]
    pub pool_token_0: Account<'info, TokenAccount>,
    
    #[account(
        init,
        payer = user,
        token::mint = token_1_mint,
        token::authority = amm_pool
    )]
    pub pool_token_1: Account<'info, TokenAccount>,
    
    #[account(
        init,
        payer = user,
        mint::decimals = 9,
        mint::authority = amm_pool
    )]
    pub lp_mint: Account<'info, Mint>,

    #[account(mut)]
    pub user: Signer<'info>,
    pub system_program: Program<'info, System>,
    pub token_program: Program<'info, Token>,
    pub rent: Sysvar<'info, Rent>,
}

#[derive(Accounts)]
pub struct AddLiquidity<'info> {
    #[account(seeds = [b"amm_pool"], bump = amm_pool.bump)]
    pub amm_pool: Account<'info, AmmPool>,

    #[account(mut, address = amm_pool.token_0)]
    pub pool_token_0: Account<'info, TokenAccount>,
    
    #[account(mut, address = amm_pool.token_1)]
    pub pool_token_1: Account<'info, TokenAccount>,
    
    #[account(mut, address = amm_pool.lp_mint)]
    pub lp_mint: Account<'info, Mint>,

    #[account(mut)]
    pub user_token_0: Account<'info, TokenAccount>,
    
    #[account(mut)]
    pub user_token_1: Account<'info, TokenAccount>,
    
    #[account(mut)]
    pub user_lp: Account<'info, TokenAccount>,

    pub user: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Swap<'info> {
    #[account(seeds = [b"amm_pool"], bump = amm_pool.bump)]
    pub amm_pool: Account<'info, AmmPool>,

    #[account(mut, address = amm_pool.token_0)]
    pub pool_token_0: Account<'info, TokenAccount>,
    
    #[account(mut, address = amm_pool.token_1)]
    pub pool_token_1: Account<'info, TokenAccount>,

    #[account(mut)]
    pub user_token_0: Account<'info, TokenAccount>,
    
    #[account(mut)]
    pub user_token_1: Account<'info, TokenAccount>,

    pub user: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

#[account]
#[derive(InitSpace)]
pub struct AmmPool {
    pub token_0: Pubkey,
    pub token_1: Pubkey,
    pub lp_mint: Pubkey,
    pub fee_basis_points: u16,
    pub bump: u8,
}

#[error_code]
pub enum AmmError {
    #[msg("Zero amount is not allowed")]
    ZeroAmount,
    #[msg("Slippage limit exceeded")]
    SlippageExceeded,
    #[msg("Initial liquidity is too low")]
    InsufficientInitialLiquidity,
}

// Fast rudimentary integer string sqrt calculation for initial LP pool mint limit
fn approximate_sqrt(number: u128) -> u128 {
    if number == 0 {
        return 0;
    }
    let mut x = number;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + number / x) / 2;
    }
    x
}
