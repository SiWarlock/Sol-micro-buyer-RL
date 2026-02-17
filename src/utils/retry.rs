use std::future::Future;
use std::time::Duration;
use tokio::time::sleep;
use tracing::warn;

/// Retry an async operation with exponential backoff.
///
/// - `max_retries`: Maximum number of attempts (1 = no retry)
/// - `base_delay_ms`: Initial delay between retries in milliseconds
/// - `op`: The async operation to retry
pub async fn retry_with_backoff<F, Fut, T, E>(
    max_retries: u32,
    base_delay_ms: u64,
    op_name: &str,
    mut op: F,
) -> std::result::Result<T, E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<T, E>>,
    E: std::fmt::Display,
{
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match op().await {
            Ok(val) => return Ok(val),
            Err(e) => {
                if attempt >= max_retries {
                    warn!(
                        op = op_name,
                        attempt,
                        max_retries,
                        error = %e,
                        "All retry attempts exhausted"
                    );
                    return Err(e);
                }
                let delay = base_delay_ms * 2u64.pow(attempt - 1);
                warn!(
                    op = op_name,
                    attempt,
                    max_retries,
                    delay_ms = delay,
                    error = %e,
                    "Retrying after error"
                );
                sleep(Duration::from_millis(delay)).await;
            }
        }
    }
}
