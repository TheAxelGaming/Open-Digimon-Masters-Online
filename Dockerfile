FROM rust:bookworm AS build
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY . .
ENV SQLX_OFFLINE=true
RUN cargo build --locked --release -p odmo-account-service -p odmo-character-service -p odmo-game-service

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 10001 odmo && useradd --no-log-init -u 10001 -g 10001 -M odmo \
    && install -d -o 10001 -g 10001 /var/lib/odmo/portal
WORKDIR /opt/odmo
COPY --from=build /src/target/release/odmo-account-service /src/target/release/odmo-character-service /src/target/release/odmo-game-service /usr/local/bin/
COPY --from=build /src/data/server-assets ./data/server-assets
RUN mkdir -p /src/crates/odmo-persistence && ln -s /opt/odmo/data /src/data
USER 10001:10001
