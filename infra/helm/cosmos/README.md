# cosmos chart

The Arcana **publishing / Cosmos** service, packaged as a Helm chart. This is
the phase-6 deployment path described in `PLAN.md` box 750:

> Deploy publishing through the Cosmos Helm chart. Require the Kubernetes
> deployment checks above before release, and repeat them for every hosted
> service added in phase 6.

The chart is deliberately **parameterized so one chart can serve many hosted
services**: a service is a *release* (its own namespace + values file), not a
new chart. Each release re-runs the same deployment check-suite — see
[Adding another hosted service](#adding-another-hosted-service-phase-6) and
[`CHECKS.md`](CHECKS.md).

## Requirements

| Requirement | Version |
| --- | --- |
| Helm | 3.x (the chart is `apiVersion: v2`; tested on the `admin@kubecu` context) |
| Kubernetes | `>=1.27.0-0` (chart `kubeVersion`); the check cluster is v1.37.x |

`values.schema.json` is **strict** (`additionalProperties: false` at every
level), so `helm lint --strict` and `helm template` reject unknown keys and
wrong types. Every key is documented and typed in `values.yaml` /
`values.schema.json`.

## What the chart deploys

- A `ServiceAccount` (created by default, `serviceAccount.create=true`).
- A `Deployment` running the service container, with readiness/liveness probes
  (a startup probe is supported but not set by default), resource
  requests/limits, and an optional non-root `securityContext`.
- A `Service` (ClusterIP by default) fronting the container.
- Optionally: a `ConfigMap` (`config.data`), an `Ingress`, a `HorizontalPodAutoscaler`,
  a `NetworkPolicy`, a `ResourceQuota` + `LimitRange`, and a `PodDisruptionBudget`.
- A `helm test` pod (`templates/tests/test-connection.yaml`) that fetches the
  Service over cluster DNS and fails on a non-2xx response.

## Quick start

```bash
# 1. Create the namespace the release will live in (the chart does NOT own it).
kubectl create namespace cosmos-ci
#    (or let helm create it:  helm install cosmos infra/helm/cosmos -n cosmos-ci --create-namespace)

# 2. Lint + render before touching the cluster.
helm lint --strict infra/helm/cosmos
helm template cosmos infra/helm/cosmos

# 3. Install.
helm install cosmos infra/helm/cosmos --namespace cosmos-ci

# 4. Verify with the chart's smoke test.
helm test cosmos --namespace cosmos-ci

# 5. Reach the service from a workstation (the port is `service.port`, 8080 by default).
kubectl --namespace cosmos-ci port-forward svc/cosmos 8080:8080
```

Upgrade, rollback and uninstall:

```bash
# Upgrade in place (atomic = roll back automatically if the upgrade fails).
helm upgrade cosmos infra/helm/cosmos --namespace cosmos-ci --atomic

# Roll back to a previous revision.
helm history cosmos --namespace cosmos-ci
helm rollback cosmos <REVISION> --namespace cosmos-ci

# Remove the release.
helm uninstall cosmos --namespace cosmos-ci
```

## Values reference (key fields)

The full annotated list lives in [`values.yaml`](values.yaml); the schema in
[`values.schema.json`](values.schema.json). The fields most likely to change:

### Identity & workload

| Key | Default | Meaning |
| --- | --- | --- |
| `nameOverride` / `fullnameOverride` | `""` | Override the generated resource name. |
| `replicaCount` | `1` | Number of pods (must be ≥ 1). |
| `image.repository` | `ghcr.io/example/arcana-server` | Container image repository. |
| `image.tag` | `""` (falls back to `Chart.appVersion`) | Image tag. |
| `image.digest` | `""` | If set, pins the image by digest and ignores `tag`. |
| `image.pullPolicy` | `IfNotPresent` | Image pull policy. |
| `image.pullSecrets` | `[]` | List of `{name}` pull secrets. |
| `command` / `args` | `[]` | Override the container entrypoint/args. |
| `resources` | requests `cpu=100m, memory=128Mi`; limits `cpu=500m, memory=512Mi` | Compute requests/limits. |

### Networking & service

| Key | Default | Meaning |
| --- | --- | --- |
| `service.enabled` | `true` | Create the `Service`. |
| `service.type` | `ClusterIP` | Service type (`ClusterIP`/`NodePort`/`LoadBalancer`). |
| `service.port` | `8080` | Port the Service exposes. |
| `service.targetPort` | `8080` | Container port the Service targets — also the container's `http` port and the probe port. The default already matches the real server image (`EXPOSE 8080`); the nginx smoke config overrides it to `80`. |
| `service.annotations` | `{}` | Annotations on the Service. |
| `ingress.enabled` | `false` | Create an `Ingress`. |
| `ingress.className` / `ingress.hosts` / `ingress.annotations` | — | Ingress routing (only rendered when `enabled`). |

### Probes & scheduling

| Key | Default | Meaning |
| --- | --- | --- |
| `livenessProbe` / `readinessProbe` | HTTP GET on `/releases` via the named `http` port | Probe configuration; omit a probe to disable it. A `startupProbe` may be added the same way (none by default). |
| `nodeSelector` / `tolerations` / `affinity` / `topologySpreadConstraints` | `{}` / `[]` / `{}` / `[]` | Scheduling controls. |
| `terminationGracePeriodSeconds` | unset | Pod termination grace period. |

### Security & config

| Key | Default | Meaning |
| --- | --- | --- |
| `podSecurityContext` / `securityContext` | non-root `{}` | Pod- and container-level security context. |
| `serviceAccount.create` | `true` | Create a dedicated ServiceAccount. |
| `serviceAccount.name` | `""` | Use an existing ServiceAccount instead. |
| `config.existingConfigMap` | `""` | Consume an existing ConfigMap (mounted via `envFrom`). |
| `config.data` | `{}` | Inline ConfigMap entries (only when no `existingConfigMap`). |
| `database.existingSecret` / `queue.existingSecret` / `storage.existingSecret` | `""` | Secret names injected via `envFrom` for each backing service. |
| `extraEnv` / `extraVolumes` / `extraVolumeMounts` | `[]` | Escape hatches for anything the chart does not model. |

### Cluster guardrails (optional, all off by default)

| Key | Default | Meaning |
| --- | --- | --- |
| `hpa.enabled` (+ `minReplicas`/`maxReplicas`/`targetCPUUtilizationPercentage`) | `false` | Autoscale the Deployment. |
| `networkPolicy.enabled` (+ `egress`) | `false` | Restrict ingress/egress. |
| `quota.enabled` (+ `hard`, `limitRange.*`) | `false` | Namespace `ResourceQuota` + `LimitRange`. |
| `podDisruptionBudget.*` | `false` | Keep a minimum number of pods available during drains. |

## Pointing the chart at the real server image

The chart default (`ghcr.io/example/arcana-server`) is a placeholder. The real
image is built by `infra/docker/build-server-image.sh` (it stages `arcana/`
**and** the sibling `mage/` checkout, vendors dependencies, and builds
`infra/docker/server.Dockerfile` fully offline):

```bash
# Build the image (default tag arcana-server:dev).
infra/docker/build-server-image.sh            # -> arcana-server:dev
# or with an explicit tag:
infra/docker/build-server-image.sh arcana-server:0.1.0
```

Then point the chart at it. The chart's default `image.repository`
(`ghcr.io/example/arcana-server`) is a placeholder; override it (and the tag)
to use the image you just built:

```yaml
image:
  repository: arcana-server   # or your registry/repo
  tag: "0.1.0"                # or set image.digest to pin by digest
```

No port change is needed: the chart default `service.targetPort` is already
`8080`, matching the server image's `EXPOSE 8080`, and the readiness/liveness
probes target the named `http` port (which maps to `targetPort`) on `/releases`.

```bash
helm upgrade --install cosmos infra/helm/cosmos \
  --namespace cosmos-ci \
  --set image.repository=arcana-server \
  --set image.tag=0.1.0
```

The app's database / queue / storage connection details are supplied through
`config.existingConfigMap` and the `database/queue/storage.existingSecret`
keys (see `examples/production.yaml`, which exposes the Service on port `80`
and forwards to the container's `8080`). For a fast, image-free sanity check of
the chart plumbing, `examples/smoke-test.yaml` runs an `nginx:alpine`
placeholder instead of the server binary — nginx listens on port `80`, so that
config overrides `service.port`/`service.targetPort` to `80` and points the
probes at `/`.

## Adding another hosted service (phase 6)

Box 750 requires the deployment checks to be **repeated for every hosted
service added in phase 6**. Because the chart is parameterized, a new hosted
service is a **new release**, not a new chart:

1. **Create a values file** for the service (e.g.
   `examples/<service>.yaml`, or a per-service override file). Set the
   service's `image`, `service.targetPort`, `config.*` / `*Secret` wiring and
   any guardrails (`quota`, `networkPolicy`, `hpa`). The strict schema will
   reject anything it does not recognise, so the values file is self-checking.
2. **Install it as its own release** in its own namespace:

   ```bash
   kubectl create namespace <service>-ci
   helm install <service> infra/helm/cosmos \
     --namespace <service>-ci \
     --create-namespace \
     -f infra/helm/cosmos/examples/<service>.yaml
   ```

3. **Re-run the full check-suite for that release** (the same suite recorded in
   [`CHECKS.md`](CHECKS.md)):
   - `helm lint --strict infra/helm/cosmos -f examples/<service>.yaml`
   - `helm template <service> infra/helm/cosmos -f examples/<service>.yaml`
   - install on a disposable cluster (or namespace)
   - `helm test <service> --namespace <service>-ci`
   - `helm upgrade` then `helm rollback`, verifying the expected behaviour
   - confirm the `ResourceQuota` / `LimitRange` (when `quota.enabled`) admit the
     workload.

Only add a **new template** to the chart if a service needs a component the
chart does not yet parameterize; every optional component is already gated
behind a `.Values.*.enabled` flag, so adding one is a backward-compatible
change.

## Examples

- [`examples/production.yaml`](examples/production.yaml) — a representative
  production configuration: real image, ingress, HPA, network policy, quota +
  limit range, disruption budget, and `config.data`. Renders 10 manifests.
- [`examples/smoke-test.yaml`](examples/smoke-test.yaml) — a minimal
  image-free configuration (`nginx:alpine`) used to validate the chart
  plumbing on a CI cluster without building the server image. Renders 6
  manifests.

## Chart layout

```
infra/helm/cosmos/
  Chart.yaml                  chart metadata
  values.yaml                 annotated default values (the full reference)
  values.schema.json          strict schema (additionalProperties: false)
  README.md                   this file
  CHECKS.md                   recorded deployment-check results
  templates/                  templated manifests (Deployment, Service, ...)
    _helpers.tpl              name/label/selector helpers
    deployment.yaml service.yaml configmap.yaml ingress.yaml hpa.yaml
    networkpolicy.yaml quota.yaml serviceaccount.yaml
    tests/test-connection.yaml  helm test pod
    NOTES.txt                 post-install notes
  examples/                   representative values files (see above)
```

Templates that are **not** part of the release (e.g. a bootstrap `Namespace`)
live under [`infra/k8s/`](../k8s/), which holds plain, un-templated manifests.