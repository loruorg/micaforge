/** The counts of the robots.txt survey, for anyone who wants to check or reuse them. */
import type { APIRoute } from "astro";
import survey from "../../data/robots-survey.json";

export const GET: APIRoute = () => Response.json(survey);
