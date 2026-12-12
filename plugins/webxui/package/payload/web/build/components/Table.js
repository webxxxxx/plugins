import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { safeHref } from "./href.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'columns',
	'rows',
	'rowKey',
	'striped',
	'density',
	'emptyText',
	'emptyAction',
	'loading',
	'selectable',
	'selectedKeys',
	'sticky',
	'actions',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<th class="wx-table-check svelte-4q4qao" scope="col"><input type="checkbox" aria-label="全选"/></th>`);
var root_1 = $.from_html(`<button type="button" class="wx-table-sort svelte-4q4qao"> </button>`);
var root_2 = $.from_html(`<th scope="col" class="wx-table-head svelte-4q4qao"><!></th>`);
var root_3 = $.from_html(`<tr class="svelte-4q4qao"><td class="wx-table-state svelte-4q4qao">加载中…</td></tr>`);
var root_4 = $.from_html(`<button type="button" class="wx-table-empty-action svelte-4q4qao"> </button>`);
var root_5 = $.from_html(`<tr class="svelte-4q4qao"><td class="wx-table-state svelte-4q4qao"><span> </span> <!></td></tr>`);
var root_6 = $.from_html(`<td class="wx-table-check svelte-4q4qao"><input type="checkbox"/></td>`);
var root_7 = $.from_html(`<span class="wx-table-badge svelte-4q4qao"> </span>`);
var root_8 = $.from_html(`<a class="wx-table-link svelte-4q4qao"> </a>`);
var root_9 = $.from_html(`<button type="button" class="wx-table-cell-action svelte-4q4qao"> </button>`);
var root_10 = $.from_html(`<td class="svelte-4q4qao"><!></td>`);
var root_11 = $.from_html(`<tr class="wx-table-row svelte-4q4qao" tabindex="0"><!><!></tr>`);
var root_12 = $.from_html(`<div><div class="wx-table-scroll svelte-4q4qao"><table class="svelte-4q4qao"><thead class="svelte-4q4qao"><tr class="svelte-4q4qao"><!><!></tr></thead><tbody class="svelte-4q4qao"><!></tbody></table></div></div>`);

export default function Table($$anchor, $$props) {
	$.push($$props, true);

	/** badge 的 tone 取行里哪个字段。 */
	/** link 的 href 取行里哪个字段。 */
	const CELL_KINDS = ["text", "badge", "link", "button"];

	const TONES = ["success", "warning", "danger", "info", "muted"];

	let columns = $.prop($$props, 'columns', 19, () => []),
		rows = $.prop($$props, 'rows', 19, () => []),
		rowKey = $.prop($$props, 'rowKey', 3, "id"),
		striped = $.prop($$props, 'striped', 3, false),
		density = $.prop($$props, 'density', 3, "md"),
		emptyText = $.prop($$props, 'emptyText', 3, "暂无数据"),
		loading = $.prop($$props, 'loading', 3, false),
		selectable = $.prop($$props, 'selectable', 3, false),
		selectedKeys = $.prop($$props, 'selectedKeys', 31, () => $.proxy([])),
		sticky = $.prop($$props, 'sticky', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 列：{ key, title, width?, align?, sortable? }。 */
	/** 行数据。 */
	/** 行唯一键字段。 */
	/** 空态操作按钮文字；点击派发 emptyAction。 */
	/** 选中行 key；可绑定。 */
	const normalizedColumns = $.derived(() => {
		if (!Array.isArray(columns())) return [];

		const seen = new Set();

		return columns().flatMap((entry) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const key = record["key"];

			if (typeof key !== "string" || key === "" || seen.has(key)) return [];

			seen.add(key);

			const title = record["title"];
			const width = record["width"];
			const align = record["align"];
			const kind = record["kind"];
			const toneKey = record["toneKey"];
			const hrefKey = record["hrefKey"];

			return [
				{
					key,
					title: typeof title === "string" && title !== "" ? title : key,
					...typeof width === "number" && Number.isFinite(width) ? { width } : {},
					...align === "center" || align === "end" ? { align } : {},
					...record["sortable"] === true ? { sortable: true } : {},
					...typeof kind === "string" && CELL_KINDS.includes(kind) ? { kind } : {},
					...typeof toneKey === "string" && toneKey !== "" ? { toneKey } : {},
					...typeof hrefKey === "string" && hrefKey !== "" ? { hrefKey } : {}
				}
			];
		});
	});

	const normalizedRows = $.derived(() => {
		if (!Array.isArray(rows())) return [];

		return rows().filter((entry) => typeof entry === "object" && entry !== null && !Array.isArray(entry));
	});

	/** rowKey 字段优先；缺少时用**原始**下标，排序不会改变它。 */
	function keyOf(row, index) {
		const value = row[rowKey()];

		return typeof value === "string" || typeof value === "number" ? String(value) : String(index);
	}

	const rowEntries = $.derived(() => $.get(normalizedRows).map((row, index) => ({ row, key: keyOf(row, index) })));
	let sortKey = $.state(null);
	let sortDirection = $.state("asc");

	const sortedRows = $.derived(() => {
		if ($.get(sortKey) === null) return $.get(rowEntries);

		const key = $.get(sortKey);
		const direction = $.get(sortDirection) === "asc" ? 1 : -1;

		return [...$.get(rowEntries)].sort((left, right) => {
			const a = left.row[key];
			const b = right.row[key];

			if (a === b) return 0;
			if (a === undefined || a === null) return 1;
			if (b === undefined || b === null) return -1;
			if (typeof a === "number" && typeof b === "number") return (a - b) * direction;

			return String(a).localeCompare(String(b)) * direction;
		});
	});

	const columnCount = $.derived(() => $.get(normalizedColumns).length + (selectable() ? 1 : 0));

	function widthOf(column) {
		return column.width !== undefined ? `${column.width}px` : undefined;
	}

	const selected = $.derived(() => {
		if (!Array.isArray(selectedKeys())) return [];

		return selectedKeys().map((key) => String(key));
	});

	function sortBy(column) {
		if (column.sortable !== true) return;

		if ($.get(sortKey) !== column.key) {
			$.set(sortKey, column.key, true);
			$.set(sortDirection, "asc");
		} else {
			$.set(sortDirection, $.get(sortDirection) === "asc" ? "desc" : "asc", true);
		}

		$$props.actions?.sortChange?.({ key: column.key, direction: $.get(sortDirection) });
	}

	function toggleRow(key) {
		const exists = $.get(selected).includes(key);

		const next = exists
			? $.get(selected).filter((item) => item !== key)
			: [...$.get(selected), key];

		selectedKeys(next);
		$$props.actions?.selectionChange?.({ keys: next });
	}

	const allSelected = $.derived(() => $.get(sortedRows).length > 0 && $.get(sortedRows).every((entry) => $.get(selected).includes(entry.key)));

	function toggleAll() {
		const keys = $.get(allSelected) ? [] : $.get(sortedRows).map((entry) => entry.key);

		selectedKeys(keys);
		$$props.actions?.selectionChange?.({ keys });
	}

	function rowClicked(entry, index) {
		$$props.actions?.rowClick?.({ rowKey: entry.key, index });
	}

	function textOf(entry, column) {
		const value = entry.row[column.key];

		return value === undefined || value === null ? "" : String(value);
	}

	function toneOf(entry, column) {
		const raw = column.toneKey === undefined ? undefined : entry.row[column.toneKey];

		return typeof raw === "string" && TONES.includes(raw) ? raw : "default";
	}

	function hrefOf(entry, column) {
		return safeHref(column.hrefKey === undefined ? undefined : entry.row[column.hrefKey]);
	}

	function cellAction(entry, column, index) {
		$$props.actions?.cellAction?.({ key: column.key, rowKey: entry.key, index });
	}

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight
		}),
		flexItemStyleOf({
			grow: $$props.grow,
			shrink: $$props.shrink,
			basis: $$props.basis,
			alignSelf: $$props.alignSelf,
			order: $$props.order,
			widthPercent: $$props.widthPercent,
			heightPercent: $$props.heightPercent
		})
	));

	var div = root_12();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-table',
			'data-sticky': sticky(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-4q4qao'
	);

	var div_1 = $.child(div);
	var table = $.child(div_1);
	var thead = $.child(table);
	var tr = $.child(thead);
	var node = $.child(tr);

	{
		var consequent = ($$anchor) => {
			var th = root();
			var input = $.child(th);

			$.remove_input_defaults(input);
			$.reset(th);
			$.template_effect(() => $.set_checked(input, $.get(allSelected)));
			$.delegated('change', input, toggleAll);
			$.append($$anchor, th);
		};

		$.if(node, ($$render) => {
			if (selectable()) $$render(consequent);
		});
	}

	var node_1 = $.sibling(node);

	$.each(node_1, 17, () => $.get(normalizedColumns), (column) => column.key, ($$anchor, column) => {
		var th_1 = root_2();
		let styles;
		var node_2 = $.child(th_1);

		{
			var consequent_1 = ($$anchor) => {
				var button = root_1();
				var text = $.only_child(button, true);

				$.template_effect(() => $.set_text(text, $.get(column).title));
				$.delegated('click', button, () => sortBy($.get(column)));
				$.append($$anchor, button);
			};

			var alternate = ($$anchor) => {
				var text_1 = $.text();

				$.template_effect(() => $.set_text(text_1, $.get(column).title));
				$.append($$anchor, text_1);
			};

			$.if(node_2, ($$render) => {
				if ($.get(column).sortable) $$render(consequent_1); else $$render(alternate, -1);
			});
		}

		$.reset(th_1);

		$.template_effect(
			($0) => {
				$.set_attribute(th_1, 'data-align', $.get(column).align);

				$.set_attribute(th_1, 'aria-sort', $.get(sortKey) === $.get(column).key
					? $.get(sortDirection) === "asc" ? "ascending" : "descending"
					: undefined);

				styles = $.set_style(th_1, '', styles, { width: $0 });
			},
			[() => widthOf($.get(column))]
		);

		$.append($$anchor, th_1);
	});

	$.reset(tr);
	$.reset(thead);

	var tbody = $.sibling(thead);
	var node_3 = $.child(tbody);

	{
		var consequent_2 = ($$anchor) => {
			var tr_1 = root_3();
			var td = $.only_child(tr_1);

			$.template_effect(() => $.set_attribute(td, 'colspan', $.get(columnCount)));
			$.append($$anchor, tr_1);
		};

		var consequent_4 = ($$anchor) => {
			var tr_2 = root_5();
			var td_1 = $.child(tr_2);
			var span = $.child(td_1);
			var text_2 = $.only_child(span, true);
			var node_4 = $.sibling(span, 2);

			{
				var consequent_3 = ($$anchor) => {
					var button_1 = root_4();
					var text_3 = $.only_child(button_1, true);

					$.template_effect(() => $.set_text(text_3, $$props.emptyAction));
					$.delegated('click', button_1, () => $$props.actions?.emptyAction?.({}));
					$.append($$anchor, button_1);
				};

				$.if(node_4, ($$render) => {
					if ($$props.emptyAction) $$render(consequent_3);
				});
			}

			$.reset(td_1);
			$.reset(tr_2);

			$.template_effect(() => {
				$.set_attribute(td_1, 'colspan', $.get(columnCount));
				$.set_text(text_2, emptyText());
			});

			$.append($$anchor, tr_2);
		};

		var alternate_3 = ($$anchor) => {
			var fragment_1 = $.comment();
			var node_5 = $.first_child(fragment_1);

			$.each(node_5, 19, () => $.get(sortedRows), (entry) => entry.key, ($$anchor, entry, index) => {
				var tr_3 = root_11();
				var node_6 = $.child(tr_3);

				{
					var consequent_5 = ($$anchor) => {
						var td_2 = root_6();
						var input_1 = $.child(td_2);

						$.remove_input_defaults(input_1);
						$.reset(td_2);

						$.template_effect(
							($0) => {
								$.set_attribute(input_1, 'aria-label', `选择第 ${$.get(index) + 1} 行`);
								$.set_checked(input_1, $0);
							},
							[() => $.get(selected).includes($.get(entry).key)]
						);

						$.delegated('click', input_1, (event) => event.stopPropagation());
						$.delegated('change', input_1, () => toggleRow($.get(entry).key));
						$.append($$anchor, td_2);
					};

					$.if(node_6, ($$render) => {
						if (selectable()) $$render(consequent_5);
					});
				}

				var node_7 = $.sibling(node_6);

				$.each(node_7, 17, () => $.get(normalizedColumns), (column) => column.key, ($$anchor, column) => {
					var td_3 = root_10();
					let styles_1;
					var node_8 = $.child(td_3);

					{
						var consequent_6 = ($$anchor) => {
							var span_1 = root_7();
							var text_4 = $.only_child(span_1, true);

							$.template_effect(
								($0, $1) => {
									$.set_attribute(span_1, 'data-tone', $0);
									$.set_text(text_4, $1);
								},
								[
									() => toneOf($.get(entry), $.get(column)),
									() => textOf($.get(entry), $.get(column))
								]
							);

							$.append($$anchor, span_1);
						};

						var consequent_8 = ($$anchor) => {
							const href = $.derived(() => hrefOf($.get(entry), $.get(column)));
							var fragment_2 = $.comment();
							var node_9 = $.first_child(fragment_2);

							{
								var consequent_7 = ($$anchor) => {
									var text_5 = $.text();

									$.template_effect(($0) => $.set_text(text_5, $0), [() => textOf($.get(entry), $.get(column))]);
									$.append($$anchor, text_5);
								};

								var alternate_1 = ($$anchor) => {
									var a_1 = root_8();
									var text_6 = $.only_child(a_1, true);

									$.template_effect(
										($0) => {
											$.set_attribute(a_1, 'href', $.get(href));
											$.set_text(text_6, $0);
										},
										[() => textOf($.get(entry), $.get(column))]
									);

									$.delegated('click', a_1, (event) => event.stopPropagation());
									$.append($$anchor, a_1);
								};

								$.if(node_9, ($$render) => {
									if ($.get(href) === undefined) $$render(consequent_7); else $$render(alternate_1, -1);
								});
							}

							$.append($$anchor, fragment_2);
						};

						var consequent_9 = ($$anchor) => {
							var button_2 = root_9();
							var text_7 = $.only_child(button_2, true);

							$.template_effect(($0) => $.set_text(text_7, $0), [
								() => textOf($.get(entry), $.get(column)) || $.get(column).title
							]);

							$.delegated('click', button_2, (event) => {
								event.stopPropagation();
								cellAction($.get(entry), $.get(column), $.get(index));
							});

							$.append($$anchor, button_2);
						};

						var alternate_2 = ($$anchor) => {
							var text_8 = $.text();

							$.template_effect(($0) => $.set_text(text_8, $0), [() => textOf($.get(entry), $.get(column))]);
							$.append($$anchor, text_8);
						};

						$.if(node_8, ($$render) => {
							if ($.get(column).kind === "badge") $$render(consequent_6); else if ($.get(column).kind === "link") $$render(consequent_8, 1); else if ($.get(column).kind === "button") $$render(consequent_9, 2); else $$render(alternate_2, -1);
						});
					}

					$.reset(td_3);

					$.template_effect(
						($0) => {
							$.set_attribute(td_3, 'data-align', $.get(column).align);
							$.set_attribute(td_3, 'data-label', $.get(column).title);
							styles_1 = $.set_style(td_3, '', styles_1, { width: $0 });
						},
						[() => widthOf($.get(column))]
					);

					$.append($$anchor, td_3);
				});

				$.reset(tr_3);
				$.template_effect(() => $.set_attribute(tr_3, 'data-row-key', $.get(entry).key));
				$.delegated('click', tr_3, () => rowClicked($.get(entry), $.get(index)));

				$.delegated('keydown', tr_3, (event) => {
					if (event.key !== "Enter") return;

					// 单元格里的按钮/链接自己处理 Enter，不能顺带触发行点击。
					const target = event.target;

					if (target instanceof Element && target.closest("button, a, input, textarea, select")) {
						return;
					}

					rowClicked($.get(entry), $.get(index));
				});

				$.append($$anchor, tr_3);
			});

			$.append($$anchor, fragment_1);
		};

		$.if(node_3, ($$render) => {
			if (loading()) $$render(consequent_2); else if ($.get(sortedRows).length === 0) $$render(consequent_4, 1); else $$render(alternate_3, -1);
		});
	}

	$.reset(tbody);
	$.reset(table);
	$.reset(div_1);
	$.reset(div);

	$.template_effect(() => {
		$.set_attribute(table, 'data-density', density());
		$.set_attribute(table, 'data-striped', striped());
		$.set_attribute(table, 'data-sticky', sticky());
	});

	$.append($$anchor, div);
	$.pop();
}

$.delegate(['change', 'click', 'keydown']);
