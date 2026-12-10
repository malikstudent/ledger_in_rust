FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
RUN cargo build --release --bin ledger_in_rust

FROM debian:bookworm-slim
COPY --from=build /src/target/release/ledger_in_rust /usr/local/bin/node
EXPOSE 8000 6000
CMD ["node"]
