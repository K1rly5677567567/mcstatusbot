# syntax=docker/dockerfile:1

FROM rust:1-slim-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/mcstatusbot /usr/local/bin/mcstatusbot
WORKDIR /data
ENV EXCEL_FILE=/data/players_online.xlsx
VOLUME ["/data"]
ENTRYPOINT ["mcstatusbot"]
