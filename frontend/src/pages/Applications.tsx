import { useCallback, useEffect, useMemo, useState } from "react";
import {
	createApplication,
	deleteApplication,
	getApplications,
	listPlants,
	markProductInStock,
	updateApplication,
} from "../api/client";
import { describeError } from "../api/errors";
import {
	formProblem,
	NOTES_LIMIT,
	plantField,
	saveThenRestock,
} from "../components/applications/formRules";
import FracClassPicker from "../components/FracClassPicker";
import ProductPicker from "../components/ProductPicker";
import { useServerToday } from "../components/useServerToday";
import { appTypeBadgeStyle, sharedStyles } from "../styles/shared";
import type { Application, ApplicationType, Plant } from "../types";
import { APPLICATION_TYPE_LABELS, isTurfOnlyApplicationType } from "../types";
import type { Product } from "../types/inventory";
import { addDaysISO, futureDateWarning, todayLocalISO } from "../utils/dates";

type ScopeFilter = "all" | "turf" | "landscape";

/** The list's `scope` query parameter; All asks for both. */
function scopeParam(scope: ScopeFilter): "turf" | "landscape" | undefined {
	return scope === "all" ? undefined : scope;
}

const PAGE_SIZE = 50;

const APP_TYPES: ApplicationType[] = [
	"PreEmergent",
	"PostEmergent",
	"Fertilizer",
	"Fungicide",
	"Insecticide",
	"GrubControl",
	"Overseed",
	"Aeration",
	"Dethatching",
	"Lime",
	"Sulfur",
	"Wetting",
	"Mowing",
	"Other",
	"Pruning",
	"PlantFertilizer",
	"Mulching",
	"Deadheading",
	"WinterProtection",
];

// @spec APP-LIST-001
export default function Applications() {
	const [apps, setApps] = useState<Application[]>([]);
	const [filter, setFilter] = useState("");
	const [scopeFilter, setScopeFilter] = useState<ScopeFilter>("all");
	const [loading, setLoading] = useState(true);
	const [error, setError] = useState<string | null>(null);
	const [showForm, setShowForm] = useState(false);
	const [editing, setEditing] = useState<Application | null>(null);
	const [deletingId, setDeletingId] = useState<number | null>(null);
	const [plants, setPlants] = useState<Plant[]>([]);
	const [hasMore, setHasMore] = useState(false);
	const [loadingMore, setLoadingMore] = useState(false);

	const fetchApps = useCallback(async () => {
		try {
			const data = await getApplications(
				filter || undefined,
				PAGE_SIZE,
				0,
				scopeParam(scopeFilter),
			);
			setApps(data);
			setHasMore(data.length === PAGE_SIZE);
			setError(null);
		} catch (e) {
			// @spec APP-LIST-005
			setError(describeError(e));
		} finally {
			setLoading(false);
		}
	}, [filter, scopeFilter]);

	useEffect(() => {
		fetchApps();
	}, [fetchApps]);

	// @spec APP-LIST-002
	const loadMore = async () => {
		setLoadingMore(true);
		try {
			const data = await getApplications(
				filter || undefined,
				PAGE_SIZE,
				apps.length,
				scopeParam(scopeFilter),
			);
			setApps((prev) => [...prev, ...data]);
			setHasMore(data.length === PAGE_SIZE);
		} catch (e) {
			setError(describeError(e));
		} finally {
			setLoadingMore(false);
		}
	};

	useEffect(() => {
		listPlants()
			.then(setPlants)
			.catch(() => setPlants([]));
	}, []);

	const plantNameById = useMemo(() => {
		const map = new Map<number, string>();
		for (const p of plants) {
			if (p.id != null) map.set(p.id, p.common_name);
		}
		return map;
	}, [plants]);

	// @spec APP-LIST-003: the server filters by scope before paging.
	const visibleApps = apps;

	// @spec APP-LIST-004
	const handleDelete = async (id: number) => {
		if (!confirm("Delete this application?")) return;
		setDeletingId(id);
		try {
			await deleteApplication(id);
			setApps((prev) => prev.filter((a) => a.id !== id));
		} catch (e) {
			setError(describeError(e));
		} finally {
			setDeletingId(null);
		}
	};

	/** The entry saved; `problem` is a follow-on failure (the stock update) to report. */
	const handleSaved = async (problem?: string) => {
		setShowForm(false);
		setEditing(null);
		await fetchApps();
		if (problem) setError(problem);
	};

	const handleEdit = (app: Application) => {
		setEditing(app);
		setShowForm(false);
		setError(null);
		if (typeof window !== "undefined") {
			window.scrollTo({ top: 0, behavior: "smooth" });
		}
	};

	const handleCancelEdit = () => {
		setEditing(null);
		setError(null);
	};

	const handleToggleAdd = () => {
		if (editing) setEditing(null);
		setShowForm((v) => !v);
	};

	return (
		<div>
			<div style={sharedStyles.headerRow}>
				<h1 style={sharedStyles.pageTitle}>Applications</h1>
				<button
					type="button"
					style={styles.addBtn}
					onClick={handleToggleAdd}
					disabled={editing != null}
				>
					{showForm ? "Cancel" : "+ Add Application"}
				</button>
			</div>

			{(showForm || editing) && (
				<ApplicationForm
					key={editing?.id ?? "new"}
					initial={editing}
					plants={plants}
					onSaved={handleSaved}
					onCancel={editing ? handleCancelEdit : () => setShowForm(false)}
					onError={setError}
				/>
			)}

			{error && <div style={sharedStyles.error}>{error}</div>}

			{/* Filters */}
			<div style={styles.filterRow}>
				<span style={styles.filterLabel}>Scope:</span>
				<div style={styles.scopeToggle}>
					{(["all", "turf", "landscape"] as ScopeFilter[]).map((s) => (
						<button
							key={s}
							type="button"
							style={{
								...styles.scopeBtn,
								...(scopeFilter === s ? styles.scopeBtnActive : {}),
							}}
							onClick={() => setScopeFilter(s)}
						>
							{s === "all" ? "All" : s === "turf" ? "Turf" : "Landscape"}
						</button>
					))}
				</div>

				<label
					htmlFor="type-filter"
					style={{ ...styles.filterLabel, marginLeft: 16 }}
				>
					Type:
				</label>
				<select
					id="type-filter"
					style={styles.select}
					value={filter}
					onChange={(e) => setFilter(e.target.value)}
				>
					<option value="">All</option>
					{APP_TYPES.map((t) => (
						<option key={t} value={t}>
							{APPLICATION_TYPE_LABELS[t]}
						</option>
					))}
				</select>
			</div>

			{loading ? (
				<p style={sharedStyles.loading}>Loading...</p>
			) : visibleApps.length === 0 ? (
				<p style={sharedStyles.empty}>No applications found.</p>
			) : (
				<table style={sharedStyles.table}>
					<thead>
						<tr>
							<th style={sharedStyles.th}>Date</th>
							<th style={sharedStyles.th}>Type</th>
							<th style={sharedStyles.th}>Target</th>
							<th style={sharedStyles.th}>Product</th>
							<th style={sharedStyles.th}>Rate/1k sqft</th>
							<th style={sharedStyles.th}>N-P-K</th>
							<th style={sharedStyles.th}>Coverage</th>
							<th style={sharedStyles.th}>Follow-up</th>
							<th style={sharedStyles.th}>Notes</th>
							<th style={sharedStyles.th}></th>
						</tr>
					</thead>
					<tbody>
						{visibleApps.map((app, index) => (
							<tr key={app.id ?? `app-${index}`}>
								<td style={sharedStyles.td}>{app.application_date}</td>
								<td style={sharedStyles.td}>
									<span
										style={appTypeBadgeStyle(
											sharedStyles.badge,
											app.application_type,
										)}
									>
										{APPLICATION_TYPE_LABELS[app.application_type]}
									</span>
								</td>
								<td style={sharedStyles.td}>
									{app.plant_id != null ? (
										(plantNameById.get(app.plant_id) ??
										`Plant #${app.plant_id}`)
									) : app.plant_name ? (
										`${app.plant_name} (deleted)`
									) : (
										<span style={styles.turfTag}>Turf</span>
									)}
								</td>
								<td style={sharedStyles.td}>{app.product_name || "-"}</td>
								<td style={sharedStyles.td}>
									{app.rate_per_1000sqft != null
										? app.rate_per_1000sqft.toFixed(2)
										: "-"}
								</td>
								<td style={sharedStyles.td}>
									{app.nitrogen_pct != null
										? `${app.nitrogen_pct}-${app.phosphorus_pct ?? 0}-${app.potassium_pct ?? 0}`
										: "-"}
								</td>
								<td style={sharedStyles.td}>
									{app.coverage_sqft != null
										? `${app.coverage_sqft.toLocaleString()} sqft`
										: "-"}
								</td>
								<td style={sharedStyles.td}>{app.follow_up_date ?? "-"}</td>
								<td style={sharedStyles.td}>{app.notes || "-"}</td>
								<td style={sharedStyles.td}>
									<div style={styles.rowActions}>
										<button
											type="button"
											style={styles.editBtn}
											onClick={() => handleEdit(app)}
											disabled={editing?.id === app.id}
										>
											{editing?.id === app.id ? "Editing…" : "Edit"}
										</button>
										<button
											type="button"
											style={styles.deleteBtn}
											onClick={() => app.id != null && handleDelete(app.id)}
											disabled={deletingId === app.id}
										>
											{deletingId === app.id ? "Deleting..." : "Delete"}
										</button>
									</div>
								</td>
							</tr>
						))}
					</tbody>
				</table>
			)}
			{!loading && hasMore && (
				<button
					type="button"
					style={styles.cancelBtn}
					onClick={loadMore}
					disabled={loadingMore}
				>
					{loadingMore ? "Loading..." : "Load older entries"}
				</button>
			)}
		</div>
	);
}

// @spec APP-FORM-001, APP-FORM-003, APP-FRAC-002
function ApplicationForm({
	initial,
	plants,
	onSaved,
	onCancel,
	onError,
}: {
	initial?: Application | null;
	plants: Plant[];
	onSaved: (problem?: string) => void;
	onCancel: () => void;
	onError: (msg: string) => void;
}) {
	const isEdit = initial != null && initial.id != null;
	const [appType, setAppType] = useState<ApplicationType>(
		initial?.application_type ?? "Fertilizer",
	);
	const [productName, setProductName] = useState(initial?.product_name ?? "");
	const [productId, setProductId] = useState<number | null>(
		initial?.product_id ?? null,
	);
	const [picked, setPicked] = useState<Product | null>(null);
	const [fracClasses, setFracClasses] = useState<string[]>(
		initial?.frac_classes ?? [],
	);
	const [date, setDate] = useState(
		initial?.application_date ?? todayLocalISO(),
	);
	const [rate, setRate] = useState(
		initial?.rate_per_1000sqft != null ? String(initial.rate_per_1000sqft) : "",
	);
	const [coverage, setCoverage] = useState(
		initial?.coverage_sqft != null ? String(initial.coverage_sqft) : "",
	);
	const [notes, setNotes] = useState(initial?.notes ?? "");
	const [nitrogenPct, setNitrogenPct] = useState(
		initial?.nitrogen_pct != null ? String(initial.nitrogen_pct) : "",
	);
	const [phosphorusPct, setPhosphorusPct] = useState(
		initial?.phosphorus_pct != null ? String(initial.phosphorus_pct) : "",
	);
	const [potassiumPct, setPotassiumPct] = useState(
		initial?.potassium_pct != null ? String(initial.potassium_pct) : "",
	);
	const [plantId, setPlantId] = useState<string>(
		initial?.plant_id != null ? String(initial.plant_id) : "",
	);
	const [followUpEnabled, setFollowUpEnabled] = useState(
		initial?.follow_up_date != null,
	);
	const [followUpDate, setFollowUpDate] = useState(
		initial?.follow_up_date ?? "",
	);
	const [submitting, setSubmitting] = useState(false);
	// @spec UI-UTIL-005
	const serverToday = useServerToday();

	const plant = plantField(appType, initial);
	const plantRequired = plant.required;
	const turfOnly = isTurfOnlyApplicationType(appType);
	const plantSelectable = plant.shown;

	// When type changes, drop any incompatible plant selection.
	useEffect(() => {
		if (turfOnly) setPlantId("");
	}, [turfOnly]);

	const setFollowUpOffset = (days: number) => {
		setFollowUpEnabled(true);
		setFollowUpDate(addDaysISO(date, days));
	};

	/** Picking from the shelf fills the name, N-P-K, FRAC classes and label rate. */
	// @spec APP-FORM-008
	const handlePick = (p: Product | null) => {
		setPicked(p);
		setProductId(p?.id ?? null);
		if (!p) return;
		setProductName(p.name);
		setNitrogenPct(p.nitrogen_pct != null ? String(p.nitrogen_pct) : "");
		setPhosphorusPct(p.phosphorus_pct != null ? String(p.phosphorus_pct) : "");
		setPotassiumPct(p.potassium_pct != null ? String(p.potassium_pct) : "");
		setFracClasses(p.frac_classes);
		// @spec INV-RATE-001
		if (p.label_rate_per_1000sqft != null)
			setRate(String(p.label_rate_per_1000sqft));
	};

	// @spec APP-FORM-005, APP-FORM-009
	const handleSubmit = async (e: React.FormEvent) => {
		e.preventDefault();
		const problem = formProblem({
			type: appType,
			plantId,
			initial,
			followUpEnabled,
			followUpDate,
			date,
		});
		if (problem) {
			onError(problem);
			return;
		}
		setSubmitting(true);
		const payload = {
			application_type: appType,
			product_name: productName || undefined,
			product_id: productId,
			application_date: date,
			rate_per_1000sqft: rate ? parseFloat(rate) : undefined,
			coverage_sqft: coverage ? parseFloat(coverage) : undefined,
			notes: notes || undefined,
			nitrogen_pct: nitrogenPct ? parseFloat(nitrogenPct) : undefined,
			phosphorus_pct: phosphorusPct ? parseFloat(phosphorusPct) : undefined,
			potassium_pct: potassiumPct ? parseFloat(potassiumPct) : undefined,
			plant_id: plantSelectable && plantId ? parseInt(plantId, 10) : undefined,
			follow_up_date:
				followUpEnabled && followUpDate ? followUpDate : undefined,
			frac_classes:
				appType === "Fungicide" && fracClasses.length > 0
					? fracClasses
					: undefined,
		};
		try {
			const restock =
				picked?.stock_status === "Out"
					? () => {
							if (
								!confirm(
									`${picked.name} is marked Out in your inventory. Mark it In stock?`,
								)
							)
								return Promise.resolve();
							return markProductInStock(picked);
						}
					: null;
			const { stockError } = await saveThenRestock(
				() =>
					isEdit && initial?.id != null
						? updateApplication(initial.id, payload)
						: createApplication(payload),
				restock,
			);
			onSaved(
				stockError
					? `Saved. Couldn't mark ${picked?.name} In stock: ${describeError(stockError)}`
					: undefined,
			);
		} catch (err) {
			onError(describeError(err));
		} finally {
			setSubmitting(false);
		}
	};

	return (
		<form onSubmit={handleSubmit} style={styles.form}>
			<div style={styles.formGrid}>
				<div>
					<label htmlFor="app-type" style={styles.formLabel}>
						Type
					</label>
					<select
						id="app-type"
						style={styles.input}
						value={appType}
						onChange={(e) => setAppType(e.target.value as ApplicationType)}
					>
						{APP_TYPES.map((t) => (
							<option key={t} value={t}>
								{APPLICATION_TYPE_LABELS[t]}
							</option>
						))}
					</select>
				</div>
				{plantSelectable && (
					<div>
						<label htmlFor="app-plant" style={styles.formLabel}>
							Plant {plantRequired ? "" : "(optional — leave blank for turf)"}
						</label>
						<select
							id="app-plant"
							style={styles.input}
							value={plantId}
							onChange={(e) => setPlantId(e.target.value)}
							required={plantRequired}
						>
							<option value="">
								{plantRequired ? "Select a plant…" : "Turf (no specific plant)"}
							</option>
							{plants.map((p) => (
								<option key={p.id ?? p.common_name} value={p.id ?? ""}>
									{p.common_name}
									{p.location ? ` (${p.location})` : ""}
								</option>
							))}
						</select>
					</div>
				)}
				<div>
					<label htmlFor="app-date" style={styles.formLabel}>
						Date
					</label>
					<input
						id="app-date"
						type="date"
						style={styles.input}
						value={date}
						onChange={(e) => setDate(e.target.value)}
						required
					/>
					{futureDateWarning(date, serverToday) && (
						<div
							role="note"
							style={{ fontSize: "0.75rem", color: "#975a16", marginTop: 4 }}
						>
							⚠ {futureDateWarning(date, serverToday)}
						</div>
					)}
				</div>
				<ProductPicker
					appType={appType}
					productId={productId}
					productName={productName}
					onPick={handlePick}
					onNameChange={setProductName}
					inputStyle={styles.input}
					labelStyle={styles.formLabel}
				/>
				{appType === "Fungicide" && (
					<FracClassPicker
						// Remount on pick so the product's confirmed classes are not overwritten
						// by the name lookup.
						key={productId ?? "manual"}
						productName={productName}
						value={fracClasses}
						onChange={setFracClasses}
						recorded={
							productId != null || (initial?.frac_classes?.length ?? 0) > 0
						}
					/>
				)}
				<div>
					<label htmlFor="app-rate" style={styles.formLabel}>
						Rate / 1k sqft
					</label>
					<input
						id="app-rate"
						type="number"
						step="0.01"
						style={styles.input}
						value={rate}
						onChange={(e) => setRate(e.target.value)}
						placeholder="lbs"
					/>
				</div>
				<div>
					<label htmlFor="app-coverage" style={styles.formLabel}>
						Coverage (sqft)
					</label>
					<input
						id="app-coverage"
						type="number"
						style={styles.input}
						value={coverage}
						onChange={(e) => setCoverage(e.target.value)}
					/>
				</div>
				<div>
					<label htmlFor="app-notes" style={styles.formLabel}>
						Notes
					</label>
					<input
						id="app-notes"
						maxLength={NOTES_LIMIT}
						style={styles.input}
						value={notes}
						onChange={(e) => setNotes(e.target.value)}
					/>
				</div>
				<div>
					<label htmlFor="app-nitrogen-pct" style={styles.formLabel}>
						N %
					</label>
					<input
						id="app-nitrogen-pct"
						type="number"
						step="0.1"
						style={styles.input}
						value={nitrogenPct}
						onChange={(e) => setNitrogenPct(e.target.value)}
						placeholder="e.g. 29"
					/>
				</div>
				<div>
					<label htmlFor="app-phosphorus-pct" style={styles.formLabel}>
						P %
					</label>
					<input
						id="app-phosphorus-pct"
						type="number"
						step="0.1"
						style={styles.input}
						value={phosphorusPct}
						onChange={(e) => setPhosphorusPct(e.target.value)}
						placeholder="e.g. 0"
					/>
				</div>
				<div>
					<label htmlFor="app-potassium-pct" style={styles.formLabel}>
						K %
					</label>
					<input
						id="app-potassium-pct"
						type="number"
						step="0.1"
						style={styles.input}
						value={potassiumPct}
						onChange={(e) => setPotassiumPct(e.target.value)}
						placeholder="e.g. 4"
					/>
				</div>
			</div>

			{/* Follow-up scheduling */}
			<div style={styles.followUpRow}>
				<label style={styles.followUpLabel}>
					<input
						type="checkbox"
						checked={followUpEnabled}
						onChange={(e) => {
							setFollowUpEnabled(e.target.checked);
							if (!e.target.checked) setFollowUpDate("");
						}}
					/>{" "}
					Schedule a follow-up
				</label>
				{followUpEnabled && (
					<>
						<input
							type="date"
							style={styles.followUpInput}
							value={followUpDate}
							min={date}
							onChange={(e) => setFollowUpDate(e.target.value)}
						/>
						<div style={styles.shortcutRow}>
							{[
								{ label: "+2 wk", days: 14 },
								{ label: "+4 wk", days: 28 },
								{ label: "+6 wk", days: 42 },
							].map((s) => (
								<button
									key={s.label}
									type="button"
									style={styles.shortcutBtn}
									onClick={() => setFollowUpOffset(s.days)}
								>
									{s.label}
								</button>
							))}
						</div>
					</>
				)}
			</div>

			<div style={styles.formActions}>
				<button type="submit" style={styles.submitBtn} disabled={submitting}>
					{submitting
						? "Saving..."
						: isEdit
							? "Update Application"
							: "Save Application"}
				</button>
				{isEdit && (
					<button
						type="button"
						style={styles.cancelBtn}
						onClick={onCancel}
						disabled={submitting}
					>
						Cancel
					</button>
				)}
			</div>
		</form>
	);
}

const styles: Record<string, React.CSSProperties> = {
	addBtn: {
		padding: "0.5rem 1rem",
		backgroundColor: "#48bb78",
		color: "#fff",
		border: "none",
		borderRadius: 6,
		cursor: "pointer",
		fontWeight: 600,
		fontSize: "0.85rem",
	},
	filterRow: {
		display: "flex",
		alignItems: "center",
		gap: 8,
		marginBottom: "1rem",
	},
	filterLabel: { fontSize: "0.85rem", color: "#4a5568" },
	select: {
		padding: "0.4rem 0.6rem",
		borderRadius: 6,
		border: "1px solid #e2e8f0",
		fontSize: "0.85rem",
	},
	deleteBtn: {
		padding: "4px 10px",
		backgroundColor: "transparent",
		color: "#e53e3e",
		border: "1px solid #e53e3e",
		borderRadius: 4,
		cursor: "pointer",
		fontSize: "0.75rem",
	},
	editBtn: {
		padding: "4px 10px",
		backgroundColor: "transparent",
		color: "#3182ce",
		border: "1px solid #3182ce",
		borderRadius: 4,
		cursor: "pointer",
		fontSize: "0.75rem",
	},
	rowActions: {
		display: "flex",
		gap: 6,
	},
	formActions: {
		display: "flex",
		gap: 8,
		alignItems: "center",
	},
	cancelBtn: {
		padding: "0.5rem 1.25rem",
		backgroundColor: "transparent",
		color: "#4a5568",
		border: "1px solid #cbd5e0",
		borderRadius: 6,
		cursor: "pointer",
		fontWeight: 600,
		fontSize: "0.85rem",
	},
	form: {
		backgroundColor: "#fff",
		borderRadius: 8,
		padding: "1rem",
		marginBottom: "1rem",
		boxShadow: "0 1px 3px rgba(0,0,0,0.08)",
	},
	formGrid: {
		display: "grid",
		gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))",
		gap: "0.75rem",
		marginBottom: "0.75rem",
	},
	formLabel: {
		display: "block",
		fontSize: "0.75rem",
		color: "#718096",
		marginBottom: 4,
		fontWeight: 600,
	},
	input: {
		width: "100%",
		padding: "0.4rem 0.6rem",
		borderRadius: 6,
		border: "1px solid #e2e8f0",
		fontSize: "0.85rem",
	},
	submitBtn: {
		padding: "0.5rem 1.5rem",
		backgroundColor: "#3182ce",
		color: "#fff",
		border: "none",
		borderRadius: 6,
		cursor: "pointer",
		fontWeight: 600,
		fontSize: "0.85rem",
	},
	scopeToggle: {
		display: "inline-flex",
		border: "1px solid #e2e8f0",
		borderRadius: 6,
		overflow: "hidden",
	},
	scopeBtn: {
		padding: "0.4rem 0.8rem",
		backgroundColor: "#fff",
		border: "none",
		cursor: "pointer",
		fontSize: "0.8rem",
		color: "#4a5568",
		borderRight: "1px solid #e2e8f0",
	},
	scopeBtnActive: {
		backgroundColor: "#3182ce",
		color: "#fff",
	},
	turfTag: {
		display: "inline-block",
		padding: "1px 8px",
		borderRadius: 10,
		fontSize: "0.7rem",
		color: "#4a5568",
		backgroundColor: "#edf2f7",
	},
	followUpRow: {
		display: "flex",
		flexWrap: "wrap" as const,
		alignItems: "center",
		gap: 12,
		padding: "0.5rem 0",
		marginBottom: "0.75rem",
		borderTop: "1px dashed #e2e8f0",
	},
	followUpLabel: {
		fontSize: "0.85rem",
		color: "#4a5568",
		fontWeight: 600,
		cursor: "pointer",
	},
	followUpInput: {
		padding: "0.4rem 0.6rem",
		borderRadius: 6,
		border: "1px solid #e2e8f0",
		fontSize: "0.85rem",
	},
	shortcutRow: {
		display: "flex",
		gap: 6,
	},
	shortcutBtn: {
		padding: "0.3rem 0.6rem",
		borderRadius: 4,
		border: "1px solid #cbd5e0",
		backgroundColor: "#f7fafc",
		cursor: "pointer",
		fontSize: "0.75rem",
		color: "#4a5568",
	},
};
