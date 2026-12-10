/** Whole cents from dollars. Halves round up, as Rust's `numeric::minor_units` does. */
export const cents = (dollars: number) => Math.round(dollars * 100)
