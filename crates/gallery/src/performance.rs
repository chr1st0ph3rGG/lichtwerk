//! Request-local catalog timings. Only durations are returned; neither SQL nor
//! parameter values, media names, or credentials are recorded.
use axum::{
    extract::Request,
    http::{HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};
use sqlx::{
    FromRow, PgPool, Postgres,
    postgres::{PgArguments, PgRow},
    query::QueryAs,
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
struct Timings {
    pool: Duration,
    query: Duration,
    measured: bool,
}

tokio::task_local! {
    static TIMINGS: Cell<Timings>;
}

fn record(pool: Duration, query: Duration) {
    let _ = TIMINGS.try_with(|cell| {
        let mut timings = cell.get();
        timings.pool += pool;
        timings.query += query;
        timings.measured = true;
        cell.set(timings);
    });
}

/// Measures the main page query separately from waiting for a pool connection.
/// Other catalog work remains part of the overall server duration.
pub async fn fetch_all<O>(
    db: &PgPool,
    query: QueryAs<'_, Postgres, O, PgArguments>,
) -> sqlx::Result<Vec<O>>
where
    O: Send + Unpin + for<'r> FromRow<'r, PgRow>,
{
    let start = Instant::now();
    let connection = db.acquire().await;
    let pool = start.elapsed();
    let mut connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            record(pool, Duration::ZERO);
            return Err(error);
        }
    };
    let start = Instant::now();
    let result = query.fetch_all(&mut *connection).await;
    record(pool, start.elapsed());
    result
}

fn header(server: Duration, timings: Timings) -> Option<HeaderValue> {
    if !timings.measured {
        return None;
    }
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    HeaderValue::from_str(&format!(
        "server;dur={:.2}, pool;dur={:.2}, db;dur={:.2}",
        ms(server),
        ms(timings.pool),
        ms(timings.query)
    ))
    .ok()
}

pub async fn measure(request: Request, next: Next) -> Response {
    TIMINGS
        .scope(Cell::new(Timings::default()), async {
            let start = Instant::now();
            let mut response = next.run(request).await;
            if let Some(value) = header(start.elapsed(), TIMINGS.with(Cell::get)) {
                response
                    .headers_mut()
                    .insert(HeaderName::from_static("server-timing"), value);
            }
            response
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn timings_are_request_local_and_contain_only_durations() {
        record(Duration::ZERO, Duration::ZERO);
        TIMINGS
            .scope(Cell::new(Timings::default()), async {
                assert!(header(Duration::ZERO, TIMINGS.with(Cell::get)).is_none());
                record(Duration::from_millis(5), Duration::from_millis(20));
                record(Duration::from_millis(2), Duration::from_millis(3));
                assert_eq!(
                    header(Duration::from_millis(40), TIMINGS.with(Cell::get))
                        .expect("timing header"),
                    "server;dur=40.00, pool;dur=7.00, db;dur=23.00"
                );
            })
            .await;
        assert!(TIMINGS.try_with(Cell::get).is_err());
    }
}
