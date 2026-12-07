{
  description = "Rusty Time - A simple time tracking tool";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      forAllSystems = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
    in
    {
      packages = forAllSystems (system:
        let pkgs = nixpkgs.legacyPackages.${system}; in {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "rustytime";
            version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            meta.mainProgram = "rt";
          };
        });

      # `rt server` as a systemd service (see README, "NixOS").
      nixosModules.default = { config, lib, pkgs, ... }:
        let
          cfg = config.services.rustytime;
          toml = pkgs.formats.toml { };
        in
        {
          options.services.rustytime = {
            enable = lib.mkEnableOption "the rustytime server (`rt server`)";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              defaultText = lib.literalMD "the rustytime flake's package";
              description = "The rustytime package to run.";
            };
            settings = lib.mkOption {
              type = toml.type;
              default = { };
              example = {
                store = { kind = "postgres"; url = "host=/run/postgresql user=rustytime dbname=rustytime"; };
                server.token = "$RT_TOKEN";
              };
              description = ''
                Contents of the server's config.toml. Defaults: an `fs` store in
                /var/lib/rustytime, `server.bind = "127.0.0.1:7878"`. This file ends up
                world-readable in the Nix store: write secrets as `$VARS` and set them
                in {option}`environmentFile`.
              '';
            };
            environmentFile = lib.mkOption {
              type = lib.types.nullOr lib.types.path;
              default = null;
              example = "/run/secrets/rustytime.env";
              description = "File with `KEY=value` lines for the service, e.g. `RT_TOKEN=...`; kept out of the Nix store.";
            };
          };

          config = lib.mkIf cfg.enable {
            services.rustytime.settings = {
              store = lib.mkDefault { kind = "fs"; path = "/var/lib/rustytime"; };
              server.bind = lib.mkDefault "127.0.0.1:7878";
            };

            systemd.services.rustytime = {
              description = "rustytime server";
              wantedBy = [ "multi-user.target" ];
              after = [ "network.target" ];
              environment.RT_CONFIG = toml.generate "rustytime.toml" cfg.settings;
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} server";
                EnvironmentFile = lib.mkIf (cfg.environmentFile != null) cfg.environmentFile;
                # User "rustytime": lets a local PostgreSQL role of that name use peer auth.
                DynamicUser = true;
                User = "rustytime";
                StateDirectory = "rustytime";
                Restart = "on-failure";
                RestartSec = 5;
              };
            };
          };
        };

      devShells = forAllSystems (system:
        let pkgs = nixpkgs.legacyPackages.${system}; in {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.default ];
            # cargo-modules: `make graph`
            packages = with pkgs; [ clippy rustfmt rust-analyzer cargo-modules ];
          };
        });
    };
}
