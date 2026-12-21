# infra/k8s

Plain Kubernetes manifests that are **not** templated by Helm.

`PLAN.md` splits the infra tree by whether Helm renders the manifest:

| Path | Contents |
| --- | --- |
| `infra/helm/cosmos/` | `Chart.yaml`, values, `templates/`, tests, README, examples — everything Helm renders for a release. |
| `infra/k8s/` (this directory) | Manifests applied directly with `kubectl`, with no templating. |

## Why this directory is not empty

The Cosmos chart renders every manifest the *release* needs. The one artifact
it intentionally does **not** own is the **Namespace** the release is installed
into — a Helm chart installs into a namespace but does not create it. That
bootstrap manifest lives here:

- [`namespace.yaml`](namespace.yaml) — the `cosmos-ci` namespace the `cosmos`
  release is installed into.

Apply it with:

```bash
kubectl apply -f infra/k8s/
```

(Equivalently, `helm install --create-namespace` will create the namespace for
you; this manifest makes the bootstrap explicit and reviewable.)

## Phase 6

Each hosted service added in phase 6 is installed as its own release in its own
namespace. Add a namespace manifest here (or use `helm install --create-namespace`),
then re-run the deployment check-suite recorded in
[`infra/helm/cosmos/CHECKS.md`](../helm/cosmos/CHECKS.md) — see the chart
README's [Adding another hosted service](../helm/cosmos/README.md#adding-another-hosted-service-phase-6)
section.