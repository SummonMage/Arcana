//! Phase 6 slice — *Asset Marketplace*.
//!
//! A catalog of asset listings carrying license records and export
//! permissions. A purchase produces an import record into the Studio
//! project that carries those export permissions; exporting a project
//! rejects [`ExportPolicy::Restricted`] assets and flags
//! [`ExportPolicy::WithAttribution`] ones with their required attribution.
//!
//! Acceptance criterion (PLAN.md, phase 6): *purchases are imported into
//! Studio with correct export permissions*.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// How a purchased asset may leave Studio: whether an export may include it
/// and what must accompany it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportPolicy {
    /// Export freely with the project.
    Unrestricted,
    /// Exportable, but the license attribution must accompany the export.
    WithAttribution,
    /// Not exportable: Studio-internal use (editor tooling, previews).
    Restricted,
}

/// A marketplace listing: an asset, its license record and export
/// permissions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    /// Unique listing id.
    pub id: String,
    /// Human-readable asset name.
    pub name: String,
    /// License identifier, e.g. `CC0-1.0` or `arcana-store-eula`.
    pub license: String,
    /// Attribution text required when the export policy is
    /// [`ExportPolicy::WithAttribution`].
    pub attribution: Option<String>,
    /// Export permissions carried from purchase into Studio.
    pub export_policy: ExportPolicy,
    /// Price in cents; `0` means free.
    pub price_cents: u64,
}

/// A purchase: what a buyer owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entitlement {
    /// The purchase record id.
    pub id: String,
    /// The buyer (Studio account).
    pub buyer: String,
    /// The listing purchased.
    pub listing_id: String,
    /// The license terms the buyer accepted.
    pub license: String,
}

/// Errors from the marketplace.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum MarketError {
    /// No listing with this id.
    #[error("unknown listing {0:?}")]
    UnknownListing(String),
    /// The buyer already owns this listing.
    #[error("listing {0:?} already purchased by {1:?}")]
    AlreadyOwned(String, String),
    /// A listing with this id already exists.
    #[error("listing {0:?} already exists")]
    DuplicateListing(String),
    /// The entitlement was not produced by a purchase.
    #[error("unknown purchase {0:?}")]
    UnknownPurchase(String),
    /// The project already imported an asset with this id.
    #[error("asset {0:?} is already imported")]
    DuplicateAsset(String),
}

/// Errors from exporting a Studio project.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ExportError {
    /// A restricted asset cannot leave Studio.
    #[error("asset {asset_id:?} is export-restricted ({license})")]
    Restricted {
        /// The project asset id that blocks the export.
        asset_id: String,
        /// The license that restricts it.
        license: String,
    },
}

/// The import record a purchase produces inside a Studio project: the
/// asset plus the export permissions it carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportRecord {
    /// The listing the asset came from.
    pub listing_id: String,
    /// The project asset id the asset was imported as.
    pub asset_id: String,
    /// Export permissions carried from the listing.
    pub export_policy: ExportPolicy,
    /// Attribution required on export (if any).
    pub attribution: Option<String>,
    /// The license identifier.
    pub license: String,
}

/// The outcome of a successful export check: attributions that must
/// accompany the exported project.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExportReport {
    /// Attribution texts the export must carry (empty for unrestricted
    /// projects).
    pub attributions: Vec<String>,
}

/// A Studio project: imported marketplace assets with their permissions.
#[derive(Debug, Default)]
pub struct StudioProject {
    name: String,
    imports: Vec<ImportRecord>,
}

impl StudioProject {
    /// Create a named, empty project.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            imports: Vec::new(),
        }
    }

    /// The project name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Imported assets, in import order.
    pub fn imports(&self) -> &[ImportRecord] {
        &self.imports
    }

    /// Import `record` into the project. Duplicate asset ids are rejected.
    pub fn import(&mut self, record: ImportRecord) -> Result<(), MarketError> {
        if self
            .imports
            .iter()
            .any(|existing| existing.asset_id == record.asset_id)
        {
            return Err(MarketError::DuplicateAsset(record.asset_id));
        }
        self.imports.push(record);
        Ok(())
    }

    /// Check whether this project can be exported, and what must accompany
    /// the export.
    ///
    /// - [`ExportPolicy::Restricted`] assets reject the export.
    /// - [`ExportPolicy::WithAttribution`] assets are flagged: the
    ///   [`ExportReport`] lists the attributions the export must carry.
    /// - [`ExportPolicy::Unrestricted`] assets export silently.
    pub fn export(&self) -> Result<ExportReport, ExportError> {
        let mut attributions = Vec::new();
        for record in &self.imports {
            match record.export_policy {
                ExportPolicy::Restricted => {
                    return Err(ExportError::Restricted {
                        asset_id: record.asset_id.clone(),
                        license: record.license.clone(),
                    });
                }
                ExportPolicy::WithAttribution => {
                    let text = record
                        .attribution
                        .clone()
                        .unwrap_or_else(|| record.asset_id.clone());
                    attributions.push(text);
                }
                ExportPolicy::Unrestricted => {}
            }
        }
        Ok(ExportReport { attributions })
    }
}

/// The marketplace: a catalog of listings, purchases and the import records
/// they produce in Studio.
#[derive(Debug, Default)]
pub struct Marketplace {
    /// Catalog listings, keyed by id.
    listings: BTreeMap<String, Listing>,
    /// Purchases, keyed by purchase id.
    purchases: BTreeMap<String, Entitlement>,
    /// Counter for the next purchase id.
    next_purchase: u64,
}

impl Marketplace {
    /// Create an empty marketplace with no listings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `listing` to the catalog. Duplicate ids are rejected.
    pub fn add_listing(&mut self, listing: Listing) -> Result<(), MarketError> {
        if self.listings.contains_key(&listing.id) {
            return Err(MarketError::DuplicateListing(listing.id));
        }
        self.listings.insert(listing.id.clone(), listing);
        Ok(())
    }

    /// The catalog listing with `id`, if any.
    pub fn listing(&self, id: &str) -> Option<&Listing> {
        self.listings.get(id)
    }

    /// Every catalog listing id, in insertion order.
    pub fn listing_ids(&self) -> Vec<String> {
        self.listings.keys().cloned().collect()
    }

    /// The purchase with `id`, if any.
    pub fn entitlement(&self, purchase_id: &str) -> Option<&Entitlement> {
        self.purchases.get(purchase_id)
    }

    /// Purchase `listing_id` as `buyer`. Produces an [`Entitlement`]
    /// carrying the listing's license; the export permissions travel with
    /// the listing into [`Marketplace::import_to_studio`].
    pub fn purchase(&mut self, buyer: &str, listing_id: &str) -> Result<Entitlement, MarketError> {
        let listing = self
            .listings
            .get(listing_id)
            .ok_or_else(|| MarketError::UnknownListing(listing_id.to_string()))?;
        if self
            .purchases
            .values()
            .any(|e| e.listing_id == listing_id && e.buyer == buyer)
        {
            return Err(MarketError::AlreadyOwned(
                listing_id.to_string(),
                buyer.to_string(),
            ));
        }
        self.next_purchase += 1;
        let entitlement = Entitlement {
            id: format!("purchase-{}", self.next_purchase),
            buyer: buyer.to_string(),
            listing_id: listing_id.to_string(),
            license: listing.license.clone(),
        };
        self.purchases
            .insert(entitlement.id.clone(), entitlement.clone());
        Ok(entitlement)
    }

    /// Import `entitlement`'s asset into `project` as `asset_id`, carrying
    /// the listing's export permissions ([`ExportPolicy`] and attribution)
    /// onto the [`ImportRecord`].
    pub fn import_to_studio<'a>(
        &self,
        entitlement: &Entitlement,
        project: &'a mut StudioProject,
        asset_id: impl Into<String>,
    ) -> Result<&'a ImportRecord, MarketError> {
        if !self.purchases.contains_key(&entitlement.id) {
            return Err(MarketError::UnknownPurchase(entitlement.id.clone()));
        }
        let listing = self
            .listings
            .get(&entitlement.listing_id)
            .ok_or_else(|| MarketError::UnknownListing(entitlement.listing_id.clone()))?;
        let record = ImportRecord {
            listing_id: listing.id.clone(),
            asset_id: asset_id.into(),
            export_policy: listing.export_policy,
            attribution: listing.attribution.clone(),
            license: listing.license.clone(),
        };
        project.import(record)?;
        Ok(project
            .imports
            .last()
            .expect("import just pushed the record"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(id: &str, policy: ExportPolicy, attribution: Option<&str>) -> Listing {
        Listing {
            id: id.to_string(),
            name: id.to_string(),
            license: "arcana-store-eula".to_string(),
            attribution: attribution.map(|t| t.to_string()),
            export_policy: policy,
            price_cents: 500,
        }
    }

    /// Acceptance criterion: *purchases are imported into Studio with
    /// correct export permissions* — an export-restricted asset is rejected
    /// on export, an attribution asset is flagged.
    #[test]
    fn purchases_import_with_correct_export_permissions() {
        let mut market = Marketplace::new();
        market
            .add_listing(listing("cc0-pack", ExportPolicy::Unrestricted, None))
            .unwrap();
        market
            .add_listing(listing(
                "font-pack",
                ExportPolicy::WithAttribution,
                Some("Font by Example Co., CC-BY-4.0"),
            ))
            .unwrap();
        market
            .add_listing(listing("editor-tools", ExportPolicy::Restricted, None))
            .unwrap();

        // Purchase and import each asset.
        let cc0 = market.purchase("studio-user", "cc0-pack").unwrap();
        let font = market.purchase("studio-user", "font-pack").unwrap();
        let tools = market.purchase("studio-user", "editor-tools").unwrap();

        let mut project = StudioProject::new("my-game");
        let cc0_record = market
            .import_to_studio(&cc0, &mut project, "assets/cc0-pack")
            .unwrap()
            .clone();
        assert_eq!(cc0_record.export_policy, ExportPolicy::Unrestricted);
        assert_eq!(cc0_record.license, "arcana-store-eula");

        let font_record = market
            .import_to_studio(&font, &mut project, "assets/font-pack")
            .unwrap()
            .clone();
        assert_eq!(font_record.export_policy, ExportPolicy::WithAttribution);
        assert_eq!(
            font_record.attribution.as_deref(),
            Some("Font by Example Co., CC-BY-4.0")
        );

        let tools_record = market
            .import_to_studio(&tools, &mut project, "assets/editor-tools")
            .unwrap()
            .clone();
        assert_eq!(tools_record.export_policy, ExportPolicy::Restricted);

        // The Studio project now carries all three imports, in order, with
        // their export permissions.
        assert_eq!(project.imports().len(), 3);
        assert_eq!(
            project.imports()[0].export_policy,
            ExportPolicy::Unrestricted
        );
        assert_eq!(
            project.imports()[1].export_policy,
            ExportPolicy::WithAttribution
        );
        assert_eq!(project.imports()[2].export_policy, ExportPolicy::Restricted);

        // Exporting with only unrestricted assets: clean, no attributions.
        let mut clean = StudioProject::new("clean");
        clean.import(cc0_record.clone()).unwrap();
        let report = clean.export().unwrap();
        assert!(report.attributions.is_empty());

        // With an attribution asset: export succeeds but is flagged with the
        // required attribution.
        let mut flagged_project = StudioProject::new("flagged");
        flagged_project.import(font_record.clone()).unwrap();
        let report = flagged_project.export().unwrap();
        assert_eq!(
            report.attributions,
            vec!["Font by Example Co., CC-BY-4.0".to_string()]
        );

        // With the restricted asset: export rejected, naming the asset.
        let mut restricted_project = StudioProject::new("restricted");
        restricted_project.import(tools_record.clone()).unwrap();
        assert_eq!(
            restricted_project.export(),
            Err(ExportError::Restricted {
                asset_id: "assets/editor-tools".to_string(),
                license: "arcana-store-eula".to_string(),
            })
        );
    }

    /// Edge cases: unknown listings, re-purchase, duplicate listings and
    /// duplicate asset ids.
    #[test]
    fn marketplace_edge_cases() {
        let mut market = Marketplace::new();
        market
            .add_listing(listing("pack", ExportPolicy::Unrestricted, None))
            .unwrap();
        assert_eq!(
            market.add_listing(listing("pack", ExportPolicy::Unrestricted, None)),
            Err(MarketError::DuplicateListing("pack".to_string()))
        );

        assert_eq!(
            market.purchase("u", "missing"),
            Err(MarketError::UnknownListing("missing".to_string()))
        );

        let entitlement = market.purchase("u", "pack").unwrap();
        assert_eq!(
            market.purchase("u", "pack"),
            Err(MarketError::AlreadyOwned(
                "pack".to_string(),
                "u".to_string()
            ))
        );
        // Another buyer can purchase the same listing.
        assert!(market.purchase("v", "pack").is_ok());

        // Importing an unrecorded entitlement fails.
        let mut project = StudioProject::new("p");
        let bogus = Entitlement {
            id: "purchase-999".into(),
            buyer: "u".into(),
            listing_id: "pack".into(),
            license: "arcana-store-eula".into(),
        };
        assert_eq!(
            market.import_to_studio(&bogus, &mut project, "a"),
            Err(MarketError::UnknownPurchase("purchase-999".to_string()))
        );

        // Duplicate asset ids are rejected.
        market
            .import_to_studio(&entitlement, &mut project, "same")
            .unwrap();
        assert_eq!(
            market.import_to_studio(&entitlement, &mut project, "same"),
            Err(MarketError::DuplicateAsset("same".to_string()))
        );
        assert_eq!(project.imports().len(), 1);
    }
}
